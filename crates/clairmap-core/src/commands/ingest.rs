//! 导入、批次与文档命令：`import`、`batch list`、`batch show`、`doc list`、`doc show`、`doc provenance`
//! （ING-001–012、PLT-009、PLT-018；规则全文见 docs/specs/ingest.md 与 command-api.md，决策见 ADR-0032）。
//!
//! 命令层只做参数转换、错误映射与结果呈现：校验、流水线、续导与报告都在 `modules::ingest`。
//!
//! # 结果与错误码
//!
//! - `import` 成功且没有失败条目、没有命中限额：成功；有失败条目或命中限额：带完整报告的 `PARTIAL`（退出码 10），
//!   错误信息只有计数，`hint` 指向 `clairmap batch show <批次 ID> --status failed`；
//! - 批次提交之后接着消费本项目的解析队列（ADR-0035 D55 第 1 点，`--no-parse` 跳过）：结果数据的 `parse` 是这次消费运行的
//!   结果；被沙箱拒绝或已有存活的消费运行时 `import` 照常成功，`parse` 里 `parse_unavailable` / `conflict` 为真、计数为 0，
//!   任务留在 `queued`，另给一条提示（sandbox.md 第 14.3 节；实现在 `super::parse`）；
//! - 参数不合规（非法 glob、大小文本、`invalid_root`、`--source-for` 没有对应的根、`limit` 越界）`USAGE`；
//!   所有根都不存在、批次或文档不存在 `NOT_FOUND`（不建批次）；
//! - ID 含糊（列出候选与真实的匹配总数）、同一批次正在另一个进程里运行、项目有存活的导入 `CONFLICT`；项目库被另一个进程
//!   长时间占用（等到 5 分钟期限仍等不到写锁，`db_busy`）也是 `CONFLICT`，建议“稍后重跑同一条命令即续导”；
//! - 归档项目（全局链记 `denied`，含导入开始之后才被并发归档，由状态探针复核）、根在本机数据之内（`own_data`，全局链记
//!   `denied`）、项目在导入中被删 `DENIED`；
//! - 密钥、库、对象的完整性问题 `INTEGRITY`；磁盘写满等 `INTERNAL`，建议“释放空间后重跑同一条命令即续导”；对象存储连续读写失败
//!   （`storage_io`）`INTERNAL`，建议检查数据目录的权限与磁盘空间，修好后重跑即续导；对象文件被别的程序占用（随手记遇到，导入里只是
//!   条目级的 `failed(locked)`）`CONFLICT`，建议稍后重跑；
//! - 来自配置的非法值（`import.max_files` 为 0、`import.max_file_size_mb` 太大）在导入时才拒绝（`USAGE`），报错写明配置键与
//!   来源，建议 `clairmap config get` 与 `clairmap config unset` 这个键。
//!
//! # 红线
//!
//! 错误信息与建议里没有路径、文件名、来源（它们是资料里的不可信文本）；下一步建议只插值批次 ID 与文档 ID。

use std::path::Path;
use std::sync::{Arc, LazyLock};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::{ErrorCode, ErrorInfo};
use clairmap_contracts::config::{Config, ImportConfig};
use clairmap_contracts::ingest::{
    BatchInfo, BatchList, BatchListParams, BatchShowParams, DocListDisplayParams, DocListParams,
    DocProvenanceDisplayParams, DocShowDisplayParams, DocumentDetail, DocumentList, DocumentNote,
    DocumentProvenance, DocumentSummary, DuplicateInfo, ImportParams, ImportReport,
    ProvenanceEntry, ReadAs,
};
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::location::{DocLocate, DocLocateParams};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::parse_cmd::{ContentBlock, ParseSummary};
use clairmap_contracts::project::{AttentionCounts, ProjectStats, ProjectTargetParams, StateCount};
use clairmap_contracts::read_as::no_command;
use serde_json::{Value, json};

use super::project::{command_error as project_command_error, target};
use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, ProgressEvent,
    ProgressPhase, Reply, Scope, id_text, is_plain_id,
};
use crate::Engine;
use crate::config::{self, ConfigError};
use crate::display::{MASK, Projected, Projection};
use crate::infra::db::{DbError, Query, SqlErrorKind};
use crate::infra::ids::HmacIds;
use crate::infra::vault::VaultError;
use crate::modules::ingest::{
    self, ImportOutcome, ImportRequest, IngestError, Phase, Progress, StateProbe,
};
use crate::modules::parse::{self, Trigger};
use crate::modules::project::{self, ProjectError, ProjectSession};
use crate::modules::resolve::{Position, ReadError};
use crate::modules::search::{
    location,
    structured::{self, Cursor},
};
use crate::runtime::Runtime;

/// 命令组。
pub(super) const GROUPS: &[Group] = &[
    Group {
        name: "batch",
        summary: "批次：查看导入批次的列表与逐项报告（含重复、跳过与失败的原因）",
    },
    Group {
        name: "doc",
        summary: "文档：列出导入的文档，查看详情与它们的出处",
    },
];

const DEFAULT_LIMIT_HELP: &str = "缺省 100，上限 10000";
const DOC_MASK_ARG: ArgSpec = ArgSpec::flag("mask", "仅本次开启遮挡");

const IMPORT_ARGS: &[ArgSpec] = &[
    super::pipeline::UNTIL_ARG,
    super::classify::CATEGORY_ARG,
    super::classify::TAG_ARG,
    ArgSpec::positional(
        "paths",
        "路径",
        "要导入的文件或文件夹，可以给多个；选项写在路径之前或之后都可以。Windows 上保留设备名（CON、NUL 等）、备用数据流写法（a.txt:流）、\\\\.\\ 设备路径与以点或空格结尾的名称会被拒绝，需要时改用 \\\\?\\ 形式",
    )
    .many()
    .required(),
    PROJECT_ARG,
    ArgSpec::option(
        "source",
        "来源",
        "批次的来源说明，如“客户 IT 邮件”“甲方共享盘”；不填则不记。去首尾空白，最长 200 个字符，不含控制字符与不可见的格式字符",
    ),
    ArgSpec::option(
        "source_for",
        "路径=来源",
        "按导入根覆盖来源，写成 路径=来源，可重复；路径必须与某个给定的导入根相同（路径里本身含 = 时取与已给导入根匹配的最长一种切分），文件根即单个文件的来源",
    )
    .many(),
    ArgSpec::flag(
        "recursive",
        "递归进入子目录；不加时目录只导入直接子文件，子目录各记一条“没有递归”的跳过",
    ),
    ArgSpec::option(
        "depth",
        "层数",
        "递归的最大深度（导入根为 0 层，给了深度即递归）；缺省不限，实现上限 256 层",
    )
    .integer(),
    ArgSpec::option(
        "include",
        "模式",
        "只导入匹配的文件（glob，如 \"*.docx\"，在 shell 里要加引号），可重复；目录始终进入。不含 / 的模式匹配任意深度的文件名，含 / 的匹配相对导入根的路径，** 跨目录；Windows 与 macOS 不区分大小写，Linux 区分",
    )
    .many(),
    ArgSpec::option(
        "exclude",
        "模式",
        "排除匹配的文件与目录（glob，规则同 --include），可重复，与配置 import.exclude 合并",
    )
    .many(),
    ArgSpec::option(
        "max_size",
        "大小",
        "单文件大小上限，如 500M、2G（单位 K、M、G、T 或 KB、MB、GB、TB，均按 1024 进制）；缺省取配置 import.max_file_size_mb，再缺省不设上限；超过的文件记为跳过",
    ),
    ArgSpec::option(
        "max_files",
        "个数",
        "一个批次最多枚举的文件数；缺省取配置 import.max_files（5000000）；超出时停止枚举并在报告里标出",
    )
    .integer(),
    ArgSpec::flag(
        "skip_hidden",
        "跳过隐藏文件与隐藏目录（Windows 的 HIDDEN 属性、Unix 的点文件）；与配置 import.skip_hidden 取“或”，配置里为 true 时单次运行关不掉。默认导入隐藏文件，因为口令与配置常放在 .env 一类的隐藏文件里",
    ),
    ArgSpec::flag(
        "cross_mounts",
        "允许跨文件系统（Unix）；默认不跨，伪文件系统（procfs、sysfs 等）无论如何都不进入",
    ),
    ArgSpec::option(
        "on_duplicate",
        "策略",
        "内容已在库里时：append 不重复存储与解析、追加一条出处（缺省，可由配置 import.on_duplicate 改），remind 不追加出处、只在报告里提醒；两种策略下，以前注销过的内容都会重新登记，报告里写明份数",
    )
    .choices(&["append", "remind"]),
    ArgSpec::flag(
        "fresh",
        "不续导同一条命令中断的批次，另起一个新批次（旧的中断批次留着）",
    ),
    ArgSpec::option(
        "max_items",
        "条数",
        "报告里每种状态最多列出的条目数；缺省 100，上限 10000；其余用 clairmap batch show 分页查看",
    )
    .integer(),
    ArgSpec::flag(
        "no_parse",
        "导入之后不接着解析（缺省接着消费本项目的解析队列，结果里带 parse；自动解析被沙箱拒绝时只提示，导入照常成功）",
    ),
    ArgSpec::flag(
        "no_ocr",
        "接着解析时不识别图片里的文字（尺寸、元数据、二维码照常；之后用 clairmap parse run --ocr-pending 补做）",
    ),
    ArgSpec::flag(
        "no_streams",
        "不收入 NTFS 备用数据流（Windows 上缺省把每个文件的命名数据流各收成一个文档，隐藏的内容也进库）",
    ),
    READ_AS_ARG,
];

/// `--read-as`（D201）：`import` 与 `doc reparse` 共用同一个选项定义（ARC-007）。
pub(super) const READ_AS_ARG: ArgSpec = ArgSpec::option(
    "read_as",
    "读法",
    "table 把 .txt 与无扩展名的文件按制表符分隔的表格读（导入文件夹时对里面全部这类文件生效，压缩包里的不算），auto 撤回指定；省略时沿用资料已存的选择，从没指定过的按普通文本读。其他扩展名不受影响。已在库里的资料读法变了会重新解析，上面人工处理过的人员可能要重新登记：先列出名单，确认才做，做完可以重新登记",
)
.choices(&["auto", "table"]);

const BATCH_LIST_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::option(
        "kind",
        "种类",
        "批次种类：import（缺省，文件与文件夹导入）、note（随手记）、expand（解析时展开容器的批次）、all",
    )
    .choices(&["import", "note", "expand", "all"]),
    ArgSpec::option(
        "limit",
        "个数",
        "最多列出的批次数，按创建时间从新到旧；缺省 50",
    )
    .integer(),
];

const BATCH_SHOW_ARGS: &[ArgSpec] = &[
    ArgSpec::positional(
        "batch",
        "批次",
        "批次：完整 ID、ID 前缀、随机后缀（至少 8 个字符）或 @last（本项目最近一次导入）；能匹配多个时报冲突并列出候选",
    )
    .required(),
    PROJECT_ARG,
    ArgSpec::option("status", "状态", "只列这种状态的条目")
        .choices(&["imported", "duplicate", "skipped", "failed"]),
    ArgSpec::option("limit", "条数", DEFAULT_LIMIT_HELP).integer(),
    ArgSpec::option("offset", "条数", "跳过前面的若干条（分页）；条目按遍历顺序排列").integer(),
];

static DOC_LIST_ARGS: LazyLock<Vec<ArgSpec>> = LazyLock::new(|| {
    vec![
    PROJECT_ARG,
    super::navigation::FORMAT, super::navigation::DIR, super::navigation::DIRECT,
    *super::navigation::ENTITY_CATEGORY, super::navigation::ENTITY_TYPE, super::classify::TAG_ARG,
    super::navigation::CATEGORY, super::navigation::SENSITIVITY,
    ArgSpec::option(
        "batch",
        "批次",
        "只列某个批次出现过的文档（批次的指定方式同 batch show）",
    ),
    ArgSpec::option("limit", "条数", DEFAULT_LIMIT_HELP).integer(),
    ArgSpec::option(
        "offset",
        "条数",
        "跳过前面的若干条（分页）；文档按首次导入时间排列",
    )
    .integer(),
    ArgSpec::option(
        "parent",
        "文档",
        "只列某个容器的直接子文件（doc show 的“所在位置”反向查）：容器的文档 ID 或前缀，规则同 doc show；不能与下面的筛选、排序同时用",
    ),
    ArgSpec::option("kind", "种类", "只列文件（file）或随手记（note）")
        .choices(&["file", "note"]),
    ArgSpec::option(
        "status",
        "状态",
        "只列这种解析状态的文档，可重复；none 是还没有解析任务的",
    )
    .choices(&[
        "pending",
        "parsed",
        "failed",
        "unsupported",
        "blocked",
        "held",
        "none",
    ])
    .many(),
    ArgSpec::option(
        "type",
        "扩展名",
        "只列这种文件类型（首次文件名的扩展名，如 pdf、docx，不分大小写），可重复；- 表示没有扩展名",
    )
    .many(),
    ArgSpec::option(
        "source",
        "文字",
        "只列来源包含这段文字的文档（看全部还在用的出处，不分大小写）",
    ),
    ArgSpec::option(
        "name",
        "文字",
        "按名查找：只列首次文件名包含这段文字的文档（不分大小写）",
    ),
    ArgSpec::option(
        "sort",
        "键",
        "排序：imported（缺省，首次导入时间）、name、size、type（扩展名）",
    )
    .choices(&["imported", "name", "size", "type"]),
    ArgSpec::flag("desc", "倒序，如按导入时间从新到旧"),
    DOC_MASK_ARG,
]
});

const DOC_SHOW_ARGS: &[ArgSpec] = &[
    ArgSpec::positional(
        "document",
        "文档",
        "文档 ID（doc_ 加 32 位十六进制）；也可只给能唯一确定文档的前缀（含 doc_ 至少 8 个字符），含糊时报冲突并列出候选",
    )
    .required(),
    PROJECT_ARG,
    ArgSpec::flag("places", "列出导入时的位置，包含多层容器"),
    ArgSpec::option("place_offset", "处数", "跳过前面的若干处导入位置，与 --places 一起用")
        .integer(),
    ArgSpec::flag(
        "content",
        "按解析结果渲染内容（每块前面是定位，如 L12-18；表格画成网格；隐藏内容与字符串兜底的块有标注）；没有解析结果时说明原因",
    ),
    ArgSpec::option(
        "limit",
        "块数",
        "每页最多的内容块数；缺省 200，上限 10000。只与 --content 一起有意义",
    )
    .integer(),
    ArgSpec::option(
        "offset",
        "块数",
        "跳过前面的若干块（按块翻页）。只与 --content 一起有意义",
    )
    .integer(),
    DOC_MASK_ARG,
];

const DOC_PROVENANCE_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("document", "文档", "文档 ID 或前缀，规则同 doc show").required(),
    PROJECT_ARG,
    ArgSpec::option("limit", "条数", DEFAULT_LIMIT_HELP).integer(),
    ArgSpec::option(
        "offset",
        "条数",
        "跳过前面的若干条（分页）；出处按导入时间排列",
    )
    .integer(),
    DOC_MASK_ARG,
];

const DOC_LOCATE_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("document", "文档", "文档 ID 或前缀，规则同 doc show").required(),
    PROJECT_ARG,
    ArgSpec::option(
        "mention",
        "提及 ID",
        "按完整提及 ID 定位；若是旧证据须核对原代次、块与载荷修订",
    ),
    ArgSpec::option("generation", "代次", "解析代次，与 --block 同用").integer(),
    ArgSpec::option("block", "块 ID", "完整块 ID，与 --generation 同用"),
    ArgSpec::option("provenance", "出处 ID", "完整出处 ID，与 --field 同用"),
    ArgSpec::option("note", "笔记 ID", "完整笔记 UUID，与 --version 同用"),
    ArgSpec::option("version", "版本 ID", "完整笔记版本 UUID，与 --note 同用"),
    ArgSpec::option("field", "字段", "区间所依据的原文字段").choices(&[
        "text",
        "key_value_key",
        "member_path",
        "file_name",
        "source",
        "origin_url",
        "referrer_url",
        "note_text",
    ]),
    ArgSpec::option("start", "字节", "原字段区间的含首字节，与 --end 同用").integer(),
    ArgSpec::option("end", "字节", "原字段区间的不含尾字节，与 --start 同用").integer(),
    ArgSpec::option(
        "expect_epoch",
        "戳",
        "预期文档修订，格式为 wall_ms:counter:客户端 ID",
    ),
    ArgSpec::option(
        "expect_mention_hlc",
        "HLC",
        "预期提及载荷的 wall_ms:counter，与 --expect-mention-by 同用",
    ),
    ArgSpec::option("expect_mention_by", "客户端 ID", "预期提及载荷的写入客户端"),
    ArgSpec::option(
        "expect_generation",
        "代次",
        "旧证据的原有效代，与 --expect-block、载荷修订同用",
    )
    .integer(),
    ArgSpec::option(
        "expect_block",
        "块 ID",
        "旧证据的原块 ID，与 --expect-generation、载荷修订同用",
    ),
    ArgSpec::option(
        "expect_provenance_hlc",
        "HLC",
        "预期出处的 wall_ms:counter，与 --expect-provenance-by 同用",
    ),
    ArgSpec::option("expect_provenance_by", "客户端 ID", "预期出处的写入客户端"),
    ArgSpec::option(
        "limit",
        "条数",
        "按整个块定位时加此项可反查提及；每页最多核对 1–8 条提及，区间定位缺省 8",
    )
    .integer(),
    ArgSpec::option("cursor", "游标", "继续检查同一位置的关联提及"),
];

// ---------------------------------------------------------------------------------------------
// 命令定义
// ---------------------------------------------------------------------------------------------

/// 导入、批次与文档命令的定义，顺序即完整帮助中的顺序。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "import",
            "导入文件或文件夹：加密入库、判重、记录来源与批次，给出逐项报告，然后接着解析（中断后重跑同一条命令即续导）",
            |engine, params: ImportParams| import(engine, params),
        )
        .mcp("ingest_path")
        .args(IMPORT_ARGS)
        .examples(&[
            Example {
                note: "导入客户提供的文件夹（递归），记录来源；中断（Ctrl-C、断电）后重跑同一条命令即从中断处续导",
                command: r#"clairmap import D:\资料\临澜科技 --recursive --source "客户提供""#,
            },
            Example {
                note: "导入几个文件",
                command: r"clairmap import D:\资料\合同.pdf D:\资料\报价单.xlsx",
            },
            Example {
                note: "过滤：排除临时文件，跳过超过 500 MB 的文件（模式要加引号，免得被 shell 展开）",
                command: r#"clairmap import D:\资料 --recursive --exclude "*.tmp" --exclude "~$*" --max-size 500M"#,
            },
            Example {
                note: "不同的根用不同的来源",
                command: r#"clairmap import D:\邮件附件 D:\共享盘 --recursive --source-for "D:\邮件附件=客户 IT 邮件" --source-for "D:\共享盘=甲方共享盘""#,
            },
            Example {
                note: "内容已在库里的只提醒、不再追加出处",
                command: r"clairmap import D:\资料 --recursive --on-duplicate remind",
            },
            Example {
                note: "文件夹里的 .txt 是制表符分隔的表，按表格读",
                command: r"clairmap import D:\资料\账号导出 --recursive --read-as table",
            },
            Example {
                note: "指定错了：带同样的目录与过滤选项再导一次，全部改回",
                command: r"clairmap import D:\资料\账号导出 --recursive --read-as auto",
            },
            Example {
                note: "不续导中断的批次，另起一个新批次；以 JSON 输出报告",
                command: r"clairmap import D:\资料 --recursive --fresh --json",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::Import, AuditAction::Parse, AuditAction::Extract, AuditAction::GraphProject, AuditAction::SearchIndex, AuditAction::PasswordAdd])
        .needs_state()
        .sample(sample_import)
        .next_steps(import_next_steps)
        .overview(3),
        CommandSpec::engine(
            "batch.list",
            "列出导入批次（缺省只列文件与文件夹导入），中断的批次标出可续导",
            |engine, params: BatchListParams| batch_list(engine, &params).map(Reply::ok),
        )
        .args(BATCH_LIST_ARGS)
        .examples(&[
            Example {
                note: "列出最近的导入批次",
                command: "clairmap batch list",
            },
            Example {
                note: "连随手记的批次一起列出，最多 10 个",
                command: "clairmap batch list --kind all --limit 10",
            },
            Example {
                note: "以 JSON 输出",
                command: "clairmap batch list --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state(),
        CommandSpec::engine(
            "batch.show",
            "查看一个批次的导入报告：计数与逐项状态（可按状态过滤、分页）",
            |engine, params: BatchShowParams| batch_show(engine, &params).map(Reply::ok),
        )
        .args(BATCH_SHOW_ARGS)
        .examples(&[
            Example {
                note: "查看最近一次导入的报告",
                command: "clairmap batch show @last",
            },
            Example {
                note: "只看失败的条目（原因码说明了为什么失败）",
                command: "clairmap batch show @last --status failed",
            },
            Example {
                note: "按完整 ID 查看，分页列出第 101 至 150 条",
                command: "clairmap batch show 0192f3c1-7a2e-7b10-8c3d-5e4f60718293 --limit 50 --offset 100",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .sample(sample_batch_show),
        CommandSpec::engine(
            "doc.list",
            "列出项目里的文档（内容级：同一内容只有一个文档），可只看某个批次出现过的",
            |engine, params: DocListDisplayParams| doc_list(engine, params).map(Reply::ok),
        )
        .args(&DOC_LIST_ARGS)
        .examples(&[
            Example {
                note: "列出文档",
                command: "clairmap doc list",
            },
            Example {
                note: "只列最近一次导入出现过的文档",
                command: "clairmap doc list --batch @last",
            },
            Example {
                note: "分页：第 21 至 40 个文档，以 JSON 输出",
                command: "clairmap doc list --limit 20 --offset 20 --json",
            },
            Example {
                note: "按名查找解析失败的 PDF，最新导入的在前",
                command: "clairmap doc list --type pdf --status failed --name 方案 --desc",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state(),
        CommandSpec::engine(
            "doc.show",
            "查看一个文档与解析结果。问答工具直接读指定文档当前正文，按块分页，下一页用最后一块的 next_offset",
            |engine, params: DocShowDisplayParams| doc_show(engine, params).map(Reply::ok),
        )
        .args(DOC_SHOW_ARGS)
        .examples(&[
            Example {
                note: "按文档 ID 查看",
                command: "clairmap doc show doc_0192f3c17a2e7b108c3d5e4f60718293",
            },
            Example {
                note: "只给 ID 前缀（含 doc_ 至少 8 个字符），以 JSON 输出",
                command: "clairmap doc show doc_0192f3c1 --json",
            },
            Example {
                note: "按解析结果渲染内容，第 201 至 400 块",
                command: "clairmap doc show doc_0192f3c17a2e7b108c3d5e4f60718293 --content --limit 200 --offset 200",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .qa_view(super::qa_tools::DOC_SHOW)
        .sample(sample_doc),
        CommandSpec::engine(
            "doc.provenance",
            "查看一个文档的全部出处：每次是在哪个批次、从哪个路径、以什么名字进来的",
            |engine, params: DocProvenanceDisplayParams| doc_provenance(engine, params).map(Reply::ok),
        )
        .args(DOC_PROVENANCE_ARGS)
        .examples(&[
            Example {
                note: "查看一个文档的全部出处",
                command: "clairmap doc provenance doc_0192f3c17a2e7b108c3d5e4f60718293",
            },
            Example {
                note: "分页，以 JSON 输出",
                command: "clairmap doc provenance doc_0192f3c1 --limit 20 --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .sample(sample_doc),
        CommandSpec::engine("doc.locate", "定位原文，并查看与所选位置相关的提及及图谱证据", doc_locate)
            .mcp("preview_block")
            .args(DOC_LOCATE_ARGS)
            .qa_view(super::qa_tools::DOC_LOCATE)
            .examples(&[
                Example { note: "按完整提及 ID 定位", command: "clairmap doc locate doc_0123456789abcdef0123456789abcdef --mention men_0123456789abcdef0123456789abcdef" },
                Example { note: "按有效解析代和原字段的 UTF-8 字节区间定位", command: "clairmap doc locate doc_0123456789abcdef0123456789abcdef --generation 2 --block blk_0123456789abcdef0123456789abcdef --field text --start 5 --end 17" },
            ])
            .effect(Effect::ReadOnly)
            .scope(Scope::Project)
            .needs_state()
            .sample(sample_doc_locate),
        super::lifecycle::doc_delete_spec(),
        super::lifecycle::gc_spec(),
    ]
}

// ---------------------------------------------------------------------------------------------
// 一致性测试用的示例参数
// ---------------------------------------------------------------------------------------------

/// 在 `scratch` 里造一小棵文件树（含一对内容相同的文件），返回它的路径。
fn sample_tree(scratch: &Path) -> String {
    let dir = scratch.join("import-sample");
    let _ = std::fs::create_dir_all(&dir);
    for (name, body) in [
        ("甲.txt", "示例内容甲"),
        ("乙.txt", "示例内容乙"),
        ("乙-副本.txt", "示例内容乙"),
    ] {
        let _ = std::fs::write(dir.join(name), body);
    }
    dir.display().to_string()
}

fn sample_import(_engine: &Engine, scratch: &Path) -> Value {
    json!({ "paths": [sample_tree(scratch)], "recursive": true, "source": "示例来源" })
}

/// 先造出一次导入，返回它的报告（取不到时为空）。
fn sample_report(engine: &Engine, scratch: &Path) -> Value {
    engine
        .run_command("import", sample_import(engine, scratch))
        .map_or(Value::Null, |reply| reply.data)
}

fn sample_batch_show(engine: &Engine, scratch: &Path) -> Value {
    let report = sample_report(engine, scratch);
    let batch = report
        .pointer("/batch/batch_id")
        .and_then(Value::as_str)
        .unwrap_or("@last");
    json!({ "batch": batch })
}

pub(super) fn sample_doc(engine: &Engine, scratch: &Path) -> Value {
    let report = sample_report(engine, scratch);
    let document = report
        .get("items")
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .find_map(|item| item.get("document_id").and_then(Value::as_str))
        })
        .unwrap_or("doc_00000000");
    json!({ "document": document })
}

pub(super) fn sample_doc_delete(engine: &Engine, scratch: &Path) -> Value {
    let report = sample_report(engine, scratch);
    let document = report["items"][0]["document_id"].clone();
    json!({"document":document, "yes":true})
}

fn sample_doc_locate(engine: &Engine, scratch: &Path) -> Value {
    let report = sample_report(engine, scratch);
    let item = report["items"].as_array().and_then(|items| {
        items
            .iter()
            .find(|item| item["document_id"].is_string() && item["provenance_id"].is_string())
    });
    match item {
        Some(item) => {
            json!({ "document": item["document_id"], "provenance": item["provenance_id"], "field": "file_name" })
        }
        None => {
            json!({ "document": "doc_00000000", "provenance": "prv_0123456789abcdef0123456789abcdef", "field": "file_name" })
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 下一步建议（PLT-018）：只插值批次 ID，不插值任何名称
// ---------------------------------------------------------------------------------------------

fn import_next_steps(data: &Value) -> Vec<String> {
    let Some(id) = id_text(data, "/batch/batch_id") else {
        return Vec::new();
    };
    let count = |name: &str| {
        data.pointer(&format!("/counts/{name}"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    let mut steps = Vec::new();
    if data
        .pointer("/pipeline/segments")
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter()
                .any(|row| row["segment"] == "llm" && row["remaining"].as_u64().unwrap_or(0) > 0)
        })
    {
        steps.push("clairmap pipeline run  # 处理已登记的模型任务".into());
    }
    if count("failed") > 0 {
        steps.push(format!(
            "clairmap batch show {id} --status failed  # 查看失败的条目与原因；修好后重新导入这些路径"
        ));
    }
    if data
        .get("limits_hit")
        .and_then(Value::as_array)
        .is_some_and(|limits| !limits.is_empty())
    {
        steps.push(
            "clairmap import <路径> --max-files <更大的个数>  # 文件数命中上限，枚举在此停止；也可用 clairmap config set import.max_files 调高"
                .to_string(),
        );
    }
    // `restored` 是 `duplicate` 的一部分，`--status duplicate` 把两种都列出来。
    if count("restored") > 0 {
        steps.push(format!(
            "clairmap batch show {id} --status duplicate  # 查看重新登记的资料，以及重复的文件与哪个文档相同"
        ));
    } else if count("duplicate") > 0 {
        steps.push(format!(
            "clairmap batch show {id} --status duplicate  # 查看重复的文件：与哪个文档相同、首次是什么时候导入的"
        ));
    }
    // 有没有进入的子目录按核心给的计数判断（`counts.dirs_not_recursive`，含没有逐条记录的）：报告里列出了哪些条目取决于
    // `--max-items` 与每种状态的条数上限，`--max-items 0` 时条目里一个也没有。
    if count("dirs_not_recursive") > 0 {
        steps.push(
            "clairmap import <路径> --recursive  # 有子目录没有进入；加上 --recursive 导入它们"
                .to_string(),
        );
    }
    // 没改的类别：命令由核心给出，只含 ID。
    steps.extend(
        data.pointer("/category/commands")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let source = if row["source"] == "import" {
                    "以前导入时指定的"
                } else {
                    "手动归的"
                };
                Some(format!(
                    "{}  # 把没改的 {} 份（{source}）改成这次指定的类别",
                    row["command"].as_str()?,
                    row["count"].as_u64()?
                ))
            }),
    );
    // `doc list --batch` 列的是“出处在这个批次里出现过”的文档：只有新增或重新登记了内容，或者重复的内容追加了出处（append）时，
    // 这个批次才有出处记录；remind 真正重复的项没有追加出处，只有跳过与失败项的批次也没有，建议它只会得到一个空列表。
    let appended = data.pointer("/batch/on_duplicate").and_then(Value::as_str) == Some("append")
        && count("duplicate") > 0;
    if count("imported") > 0 || count("restored") > 0 || appended {
        steps.push(format!(
            "clairmap doc list --batch {id}  # 列出这个批次里的文档"
        ));
    }
    // 接着解析的结果（`parse` 对象）：有失败的文档、或沙箱不可用时的建议（固定文字，不插值名称）。
    steps.extend(super::parse::parse_steps_in(data));
    steps
}

// ---------------------------------------------------------------------------------------------
// 会话与配置
// ---------------------------------------------------------------------------------------------

/// 为写入取项目会话（`import`、`note add`）：`--project` > 上下文 > 默认项目；归档项目被拒绝，并在全局链为 `action` 记一条
/// `denied`（PRJ-006）。
pub(super) fn write_session(
    engine: &Engine,
    project: Option<&str>,
    action: AuditAction,
) -> Result<(Arc<Runtime>, ProjectSession), CommandError> {
    let (runtime, current) = target(engine, project)?;
    let session =
        project::open_session_for_write_as(&runtime.project_env(), &current.record.id, action)
            .map_err(project_command_error)?;
    Ok((runtime, session))
}

/// 为读取取项目会话（`batch`、`doc`、`parse status`）：归档项目可读。
pub(super) fn read_session(
    engine: &Engine,
    project: Option<&str>,
) -> Result<(Arc<Runtime>, ProjectSession), CommandError> {
    let (runtime, current) = target(engine, project)?;
    let session = project::open_session_for_read(&runtime.project_env(), &current.record.id)
        .map_err(project_command_error)?;
    Ok((runtime, session))
}

/// 导入与随手记在修改数据前确定本次使用的导入策略及报告遮挡模式（ARC-013、SEC-012）。
pub(super) fn write_config(
    engine: &Engine,
    runtime: &Runtime,
    project_id: &str,
) -> Result<Config, CommandError> {
    let stored =
        project::config_values(&runtime.global, project_id).map_err(project_command_error)?;
    config::resolve(
        &runtime.locations.data_dir.path,
        engine.env(),
        Some(&stored),
    )
    .map(|resolved| resolved.config)
    .map_err(|error| config_failure(&error))
}

#[cfg(test)]
pub(super) fn import_config(
    engine: &Engine,
    runtime: &Runtime,
    project_id: &str,
) -> Result<ImportConfig, CommandError> {
    write_config(engine, runtime, project_id).map(|config| config.import)
}

fn display_mask(
    engine: &Engine,
    runtime: &Runtime,
    session: &ProjectSession,
    force_mask: bool,
) -> Result<bool, CommandError> {
    if force_mask {
        return Ok(true);
    }
    project::effective_mask(&runtime.project_env(), engine.env(), &session.id)
        .map_err(project_command_error)
}

fn config_failure(error: &ConfigError) -> CommandError {
    match error {
        ConfigError::Io { .. } => CommandError::new(ErrorCode::Internal, error.to_string())
            .with_hint("检查数据目录的权限与磁盘空间"),
        ConfigError::BadFile { .. } => CommandError::new(ErrorCode::Usage, error.to_string())
            .with_hint(
                "按提示修正配置文件 config.toml，或把它移走后重新运行（移走会恢复全部缺省值，数据库内存保护也会回到默认的关）",
            ),
        _ => super::config::command_error(error),
    }
}

// ---------------------------------------------------------------------------------------------
// 错误映射（设计第 9 节）
// ---------------------------------------------------------------------------------------------

const DOCTOR_HINT: &str = "运行 clairmap doctor 查看详情与修复建议";

/// 建议里“另一个进程长时间占用项目库”的说法：导入重试到 5 分钟期限仍等不到写锁（`db_busy`）。
const DB_BUSY_HINT: &str = "另一个进程长时间占用项目库（另一个 clairmap 命令、备份软件或杀毒软件）：稍后重跑同一条命令即续导，已写入的内容不受影响";

/// 对象文件被别的程序占用（杀毒软件、搜索索引、备份程序扫描文件时常见）：不是损坏，也没有被改动。
const LOCKED_HINT: &str = "对象文件正被别的程序占用（杀毒软件、索引服务或备份程序）：稍后重跑同一条命令；该文件没有被判定为损坏，也没有被改动";

/// 对象存储连续读写失败（`storage_io`）：不是资料的问题，是数据目录所在的磁盘或权限出了问题。
const STORAGE_IO_HINT: &str = "对象存储连续读写失败：检查数据目录的权限与所在磁盘的剩余空间与健康状况（clairmap doctor 可以查看数据目录的位置），修好后重跑同一条命令即续导，已写入的内容不受影响";

/// 参数报错里的配置键：来自配置的非法值，报错写成“键（配置）…”（`modules::ingest::request`，如 `import.max_files（配置）至少为 1`），
/// 返回那个键；命令行参数的错误没有这个形态，返回 `None`。命令层据此把建议从“看用法”换成“看并改配置键”。
pub(super) fn config_key_of(reason: &str) -> Option<&str> {
    let (key, _) = reason.split_once("（配置）")?;
    (key.starts_with("import.")
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_')))
    .then_some(key)
}

/// 来自配置的非法值的建议：值不是用户在命令行上给的，要去改配置键。
fn config_value_hint(key: &str) -> String {
    format!(
        "这个值来自配置键 {key}（不是命令行参数）：clairmap config get {key} 查看当前值，clairmap config unset {key} 恢复缺省值，或用 clairmap config set {key} <合法的值> 改正；\
         若它在项目层设置过（clairmap project show 可见），用 clairmap project config-unset {key}；来自环境变量时改正或删除对应的 CLAIRMAP_ 变量"
    )
}

/// 导入、批次与文档模块的错误转为命令错误。信息与建议里没有路径与名称。
pub(super) fn ingest_error(error: IngestError) -> CommandError {
    let message = error.to_string();
    let (code, hint): (ErrorCode, String) = match error {
        IngestError::Usage { reason } => match config_key_of(reason) {
            Some(key) => (ErrorCode::Usage, config_value_hint(key)),
            None => (
                ErrorCode::Usage,
                "运行 clairmap <命令> -h 查看用法与示例".to_string(),
            ),
        },
        IngestError::NotFound { .. } => (
            ErrorCode::NotFound,
            "检查给出的路径或 ID 是否正确；clairmap batch list 列出批次，clairmap doc list 列出文档"
                .to_string(),
        ),
        IngestError::Conflict { .. } => return CommandError::new(ErrorCode::Conflict, message),
        IngestError::Ambiguous { ids, total } => (
            ErrorCode::Conflict,
            // 候选只列了前几个：告诉用户还有多少没有列出，再多给几个字符就能缩小范围。
            if total > ids.len() {
                format!(
                    "共 {total} 个匹配，只列出了前 {} 个：用更长的 ID 缩小范围；clairmap batch list 与 clairmap doc list 列出完整 ID",
                    ids.len()
                )
            } else {
                "用更长的 ID 指定；clairmap batch list 与 clairmap doc list 列出完整 ID".to_string()
            },
        ),
        IngestError::Denied { .. } => (
            ErrorCode::Denied,
            "导入的路径不能落在 clairmap 自己的数据目录或密钥目录之内；换成资料所在的路径".to_string(),
        ),
        IngestError::Integrity { .. } | IngestError::Vault(VaultError::Integrity) => {
            (ErrorCode::Integrity, DOCTOR_HINT.to_string())
        }
        IngestError::Vault(VaultError::StorageFull) => (
            ErrorCode::Internal,
            "磁盘空间不足：释放空间后重跑同一条命令即续导，已写入的内容不受影响".to_string(),
        ),
        IngestError::Vault(VaultError::Io { .. }) => {
            (ErrorCode::Internal, STORAGE_IO_HINT.to_string())
        }
        // 对象文件被别的程序占用（Windows 共享冲突、锁冲突，重试后仍冲突）：不是损坏，暂时的。导入里它只是条目级的 failed(locked)，
        // 走到这里的是随手记写入或读取对象时遇到的占用。
        IngestError::Vault(VaultError::Locked) => (ErrorCode::Conflict, LOCKED_HINT.to_string()),
        IngestError::Vault(VaultError::ProjectGone) => (
            ErrorCode::Denied,
            "项目目录或项目密钥不见了（项目可能在导入期间被删除）；运行 clairmap project list 确认项目是否还在"
                .to_string(),
        ),
        IngestError::Db(DbError::OpConflict) => (
            ErrorCode::Conflict,
            "同一批次正在另一个进程里运行：等它结束后重跑，或加 --fresh 另起一个新批次".to_string(),
        ),
        // 项目库被别的进程占着，重试到期限仍等不到写锁：暂时的，批次留在可续状态，稍后重跑即续导。
        IngestError::Db(DbError::Busy { .. }) => (ErrorCode::Conflict, DB_BUSY_HINT.to_string()),
        IngestError::Sql(ref sql) if sql.kind() == SqlErrorKind::Busy => {
            (ErrorCode::Conflict, DB_BUSY_HINT.to_string())
        }
        // 数据库层的其他失败沿用项目命令的映射（完整性问题为 INTEGRITY，其余为内部错误）。
        IngestError::Db(db) => return project_command_error(ProjectError::Db(db)),
        IngestError::Sql(sql) if sql.is_integrity() || sql.environment().is_some() => {
            return project_command_error(ProjectError::Sql(sql));
        }
        IngestError::Sql(_)
        | IngestError::Audit(_)
        | IngestError::Id(_)
        | IngestError::Vault(_) => (ErrorCode::Internal, DOCTOR_HINT.to_string()),
    };
    CommandError::new(code, message).with_hint(hint)
}

/// 根落在本机数据之内：在全局链记 `denied`（导入核心拿不到全局库，由命令层记账，LOG-003），再映射为 `DENIED`。
fn own_data_denied(
    runtime: &Runtime,
    session: &ProjectSession,
    error_class: &'static str,
) -> CommandError {
    match project::record_denied(
        &runtime.project_env(),
        AuditAction::Import,
        &session.id,
        error_class,
    ) {
        ProjectError::Denied { .. } => CommandError::new(
            ErrorCode::Denied,
            "导入被拒绝：给出的路径落在 clairmap 自己的数据目录或密钥目录之内，本机数据不能当作资料导入",
        )
        .with_hint("换成资料所在的路径；clairmap key path 与 clairmap doctor 可以查看密钥目录与数据目录的位置"),
        // 记账本身失败（审计写入失败）：操作按失败处理。
        other => project_command_error(other),
    }
}

// ---------------------------------------------------------------------------------------------
// 命令实现
// ---------------------------------------------------------------------------------------------

/// 核心的进度事件转为适配层的公开形态：只有计数。
fn event_of(progress: Progress) -> ProgressEvent {
    ProgressEvent {
        batch_id: progress.batch_id,
        phase: match progress.phase {
            Phase::Scanning => ProgressPhase::Scanning,
            Phase::Resuming { done } => ProgressPhase::Resuming { done },
            Phase::Importing => ProgressPhase::Importing,
            Phase::Finishing => ProgressPhase::Finishing,
        },
        files_seen: progress.files_seen,
        completed: progress.completed,
        bytes_done: progress.bytes_done,
        stalled: progress.stalled,
    }
}

/// 导入请求：命令参数、有效配置、密钥目录（核心据此把它与数据目录一起排除在资料之外，自身数据保护），以及项目状态探针。
///
/// 探针读项目在全局注册表里的状态（核心拿不到全局库，由命令层包 `project::registry_state`）：导入登记长操作之后复核一次，
/// 读到已归档就拒绝并在全局链记 `denied`，补上“导入读到 active 之后、登记之前被并发归档”的检查—执行竞态（PRJ-006）。
/// 没有探针就没有这一道复核，所以请求只能经这里构造。
pub(super) fn import_request(
    runtime: &Arc<Runtime>,
    session: &ProjectSession,
    params: ImportParams,
    config: ImportConfig,
) -> ImportRequest {
    let probe_runtime = Arc::clone(runtime);
    let project_id = session.id.clone();
    ImportRequest::new(params, config)
        .with_key_dir(runtime.locations.key_dir.path.clone())
        .with_state_probe(StateProbe::new(move || {
            project::registry_state(&probe_runtime.project_env(), &project_id)
        }))
}

fn import(engine: &Engine, params: ImportParams) -> Result<Reply<ImportReport>, CommandError> {
    if params.no_parse && params.until.is_some() {
        return Err(CommandError::usage("--no-parse 与 --until 不能同用"));
    }
    let until = params.until.unwrap_or_default();
    let (runtime, session) = write_session(engine, params.project.as_deref(), AuditAction::Import)?;
    let config = write_config(engine, &runtime, &session.id)?;
    let masked = engine.mcp_access.is_none() && config.display.mask_secrets;
    let log =
        super::runtime_log::RuntimeLog::new(runtime.locations.data_dir.path.clone(), config.log);
    let no_parse = params.no_parse;
    let no_ocr = params.no_ocr;
    let read_as = params.read_as;
    // 回执里重新导入的命令要带上同样的接续选项（D201）。
    let mut follow = match (no_parse, params.until) {
        (true, _) => " --no-parse".to_string(),
        (false, Some(until)) => super::parse::until_option(until),
        (false, None) => String::new(),
    };
    if no_ocr {
        follow.push_str(" --no-ocr");
    }
    let mut request = import_request(&runtime, &session, params, config.import);
    if let Some(access) = &engine.mcp_access {
        request.allowed_roots = Some(access.roots.iter().map(std::path::PathBuf::from).collect());
    }
    let progress = |progress: Progress| engine.emit_progress(event_of(progress));
    match ingest::run_import(&session, &request, &progress) {
        Ok(outcome) => {
            log.import(engine, &session, &outcome.report);
            let (parsed, pipeline) = if no_parse {
                super::search::auto(engine, &session);
                (None, None)
            } else {
                super::pipeline::auto_follow(
                    engine,
                    &runtime,
                    &session,
                    super::pipeline::Followup {
                        until,
                        trigger: Trigger::Import,
                        no_ocr,
                        parse_limit: None,
                    },
                )
            };
            let mut outcome = outcome;
            fill_outcomes(&session, &mut outcome.report, &follow)?;
            // 先放进报告再遮挡：摘要里也有文件名。
            outcome.report.pipeline = pipeline;
            fill_registered(engine, &runtime, &session, &mut outcome.report, read_as)?;
            Ok(import_reply(outcome, parsed, masked))
        }
        Err(IngestError::Denied {
            error_class: "mcp_root_denied",
        }) => Err(CommandError::new(
            ErrorCode::Denied,
            "路径不在此 MCP 客户端允许的根目录内",
        )),
        Err(IngestError::Denied { error_class }) => {
            Err(own_data_denied(&runtime, &session, error_class))
        }
        Err(error) => Err(ingest_error(error)),
    }
}

pub(crate) fn mcp_upload(
    engine: &Engine,
    params: clairmap_contracts::mcp::McpUpload,
    bytes: &[u8],
) -> Result<ImportReport, CommandError> {
    if engine.mcp_access.is_none() {
        return Err(CommandError::new(ErrorCode::Denied, "MCP 文件须经授权分派"));
    }
    let _scope = crate::runtime::WriteCommandScope::enter(true);
    let (runtime, session) = write_session(engine, params.project.as_deref(), AuditAction::Import)?;
    let config = write_config(engine, &runtime, &session.id)?;
    if config
        .import
        .max_file_size_mb
        .is_some_and(|max| bytes.len() as u64 > max.saturating_mul(1024 * 1024))
    {
        return Err(CommandError::usage("文件超过项目导入大小限制"));
    }
    let lock = super::lifecycle::mutation_lock(engine, &session, AuditAction::Import)?;
    let mut report = ingest::run_upload(
        &session,
        &params.file_name,
        bytes,
        params.source.as_deref(),
        params.on_duplicate.unwrap_or(config.import.on_duplicate),
        params.read_as,
    )
    .map_err(ingest_error)?;
    drop(lock);
    (report.parse, report.pipeline) = super::pipeline::auto_follow(
        engine,
        &runtime,
        &session,
        super::pipeline::Followup {
            until: params.until.unwrap_or_default(),
            trigger: Trigger::Import,
            no_ocr: params.no_ocr,
            parse_limit: None,
        },
    );
    fill_outcomes(&session, &mut report, "")?;
    fill_registered(engine, &runtime, &session, &mut report, params.read_as)?;
    super::log::checkpoint_global_chain(engine);
    Ok(report)
}

/// 有失败条目或命中限额时结果集为 `PARTIAL`：`data` 仍是完整报告（含接着解析的结果 `parse`）。
fn import_reply(
    outcome: ImportOutcome,
    parse: Option<ParseSummary>,
    masked: bool,
) -> Reply<ImportReport> {
    let held = outcome
        .report
        .registered_loss
        .as_ref()
        .and_then(|loss| loss.held.clone());
    let incomplete = outcome.is_partial();
    // 按留下几份定：处理完以后名单里可能已经没有人，读法照样没改。
    let unread = outcome
        .report
        .read_as
        .as_ref()
        .map_or(0, |read| read.registered_entities);
    let partial = incomplete || held.is_some() || unread > 0;
    let mut report = outcome.report;
    report.parse = parse;
    if masked {
        mask_import_report(&mut report);
    }
    if !partial {
        return Reply::ok(report);
    }
    let failed = report.counts.failed;
    let mut parts = Vec::new();
    if let Some(held) = held {
        parts.push(super::registered::unread(&held));
    } else if unread > 0 {
        parts.push(format!(
            "{unread} 份没改读法：当时上面有人工处理过的实体，现在已经不受影响，再做一次就改"
        ));
    }
    if failed > 0 {
        parts.push(format!("{failed} 个条目失败"));
    }
    if !report.limits_hit.is_empty() {
        parts.push(format!(
            "命中限额（{}），枚举在此停止",
            report.limits_hit.join("、")
        ));
    }
    let id = report.batch.batch_id.as_str();
    let hint = if !incomplete {
        Some("名单与逐份确认的命令在结果里".to_string())
    } else if failed > 0 && is_plain_id(id) {
        Some(format!(
            "运行 clairmap batch show {id} --status failed 查看失败的条目与原因，修好后重新导入这些路径"
        ))
    } else {
        Some("提高 --max-files（或配置 import.max_files）后重新导入".to_string())
    };
    let error = ErrorInfo {
        advice: None,
        code: ErrorCode::Partial,
        message: parts.join("；"),
        hint,
    };
    Reply::failed(report, error)
}

/// 没改的类别（ING-017），读法的汇总与逐条回执（D201）：接续解析之后再算，子文件与任务的实际结果才在里面。
fn fill_outcomes(
    session: &ProjectSession,
    report: &mut ImportReport,
    follow: &str,
) -> Result<(), CommandError> {
    let context = ingest::read_as_report::CommandContext {
        project: &session.id,
        follow,
    };
    session
        .db
        .read(|view| {
            ingest::kept_category::fill(view, report, &session.id)?;
            ingest::read_as_report::fill(view, report, &context)
        })
        .map_err(|error| ingest_error(error.into()))
}

/// 改读法的资料上有人工处理过的实体而留着的资料，连同名单（D201、EXT-010）。没有留下的什么都不加。
fn fill_registered(
    engine: &Engine,
    runtime: &Runtime,
    session: &ProjectSession,
    report: &mut ImportReport,
    read_as: Option<ReadAs>,
) -> Result<(), CommandError> {
    let Some(read_as) = read_as else {
        return Ok(());
    };
    let ocr = super::parse::ocr_ready(
        super::parse::ocr_config(engine, runtime).enabled,
        &runtime.locations,
        true,
    );
    let held = session
        .db
        .read(|view| {
            let documents = ingest::waiting_consent(view, &report.batch.batch_id, read_as)?;
            super::registered::preview(view, &documents, Some(read_as), ocr)
        })
        .map_err(|error| ingest_error(error.into()))?;
    if held.is_none() {
        return Ok(());
    }
    // 接续解析弄没的登记与留下的写在一处，各说各的。
    let lost = report
        .pipeline
        .as_mut()
        .and_then(|run| run.registered_loss.take());
    let mut loss = super::registered::with_hold(lost, held, &session.id);
    if let Some(loss) = &mut loss {
        super::registered::redact(engine, loss);
    }
    report.registered_loss = loss;
    Ok(())
}

fn batch_list(engine: &Engine, params: &BatchListParams) -> Result<BatchList, CommandError> {
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let masked = display_mask(engine, &runtime, &session, false)?;
    let mut list = ingest::batch_list(&session, params).map_err(ingest_error)?;
    if masked {
        for row in &mut list.batches {
            mask_batch_info(&mut row.batch);
        }
    }
    Ok(list)
}

fn batch_show(engine: &Engine, params: &BatchShowParams) -> Result<ImportReport, CommandError> {
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let masked = display_mask(engine, &runtime, &session, false)?;
    let mut report = ingest::batch_report(&session, params).map_err(ingest_error)?;
    fill_outcomes(&session, &mut report, "")?;
    if masked {
        mask_import_report(&mut report);
    }
    Ok(report)
}

fn doc_list(engine: &Engine, params: DocListDisplayParams) -> Result<DocumentList, CommandError> {
    let (params, force_mask) = params.into_parts();
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let masked = display_mask(engine, &runtime, &session, force_mask)?;
    let mut list = session
        .db
        .read(|view| {
            let mut list = match doc_list_snapshot(view, &params) {
                Ok(list) => list,
                Err(error) => return Ok(Err(error)),
            };
            let waiting = super::registered::reparse_waiting(view)?;
            for document in &mut list.documents {
                document.reparse_waiting = waiting.get(&document.document_id).copied();
            }
            Ok(Ok(list))
        })
        .map_err(|error| ingest_error(error.into()))?
        .map_err(ingest_error)?;
    if masked {
        for document in &mut list.documents {
            mask_document_summary(document);
        }
    }
    Ok(list)
}

fn doc_list_snapshot(
    view: &Query<'_>,
    params: &DocListParams,
) -> Result<DocumentList, IngestError> {
    let navigation = crate::modules::navigation::filtered(params);
    if navigation {
        if params.parent.is_some() || (params.dir_direct && params.dir.is_none()) {
            return Err(IngestError::Usage {
                reason: "目录筛选须给 --dir，且不能与 --parent 同用",
            });
        }
        if params
            .dir
            .as_deref()
            .is_some_and(|id| !crate::modules::navigation::valid_directory(id))
        {
            return Err(IngestError::Usage {
                reason: "须给出 doc facets 返回的目录 ID",
            });
        }
        return crate::modules::navigation::document_list(view, params);
    }
    if params.status.is_empty() {
        let mut list = ingest::document_list_with(view, params, None)?;
        let document_ids: Vec<String> = list
            .documents
            .iter()
            .map(|document| document.document_id.clone())
            .collect();
        let states: std::collections::HashMap<_, _> =
            parse::document_parse_states(view, &document_ids)?
                .into_iter()
                .collect();
        for document in &mut list.documents {
            document.parse_status = states.get(&document.document_id).cloned();
        }
        return Ok(list);
    }
    // `--status` 先过滤再分页，回填每行时使用同一份状态。
    let states = parse::all_document_parse_states(view)?;
    let wanted = |id: &str| {
        let state = states.get(id).copied();
        params
            .status
            .iter()
            .any(|filter| filter.as_status() == state)
    };
    let mut list = ingest::document_list_with(view, params, Some(&wanted))?;
    for document in &mut list.documents {
        document.parse_status = states
            .get(&document.document_id)
            .map(|value| (*value).to_string());
    }
    Ok(list)
}

/// `project stats`（ADR-0043 D136）：导入一侧的数来自导入模块，解析状态来自 parse 模块，口径同 `doc list` 的 `parse_status`。
pub(super) fn project_stats(
    engine: &Engine,
    params: &ProjectTargetParams,
) -> Result<ProjectStats, CommandError> {
    use clairmap_contracts::parse_cmd::codes::doc_parse;
    let (_runtime, session) = read_session(engine, params.project.as_deref())?;
    let (totals, states) = session
        .db
        .read(|view| {
            Ok((
                ingest::document_totals(view)?,
                parse::all_document_parse_states(view)?,
            ))
        })
        .map_err(|error| ingest_error(error.into()))?;
    let documents = totals.files + totals.notes;
    let count = |state: &str| states.values().filter(|value| **value == state).count() as u64;
    let mut parse: Vec<StateCount> = [
        doc_parse::PENDING,
        doc_parse::PARSED,
        doc_parse::FAILED,
        doc_parse::UNSUPPORTED,
        doc_parse::BLOCKED,
        doc_parse::HELD,
    ]
    .into_iter()
    .map(|state| StateCount {
        state: state.to_string(),
        count: count(state),
    })
    .collect();
    let with_tasks: u64 = parse.iter().map(|entry| entry.count).sum();
    parse.push(StateCount {
        state: "none".to_string(),
        count: documents.saturating_sub(with_tasks),
    });
    Ok(ProjectStats {
        project_id: session.id.clone(),
        documents,
        files: totals.files,
        notes: totals.notes,
        total_size: totals.total_size,
        batches: totals.batches,
        attention: AttentionCounts {
            awaiting_password: count(doc_parse::BLOCKED),
            parse_failed: count(doc_parse::FAILED),
            held: count(doc_parse::HELD),
        },
        parse,
    })
}

/// `doc show --content` 每页的块数上限（`--limit` 的钳制上限；缺省 200，ADR-0035 D55 第 5 点）。
const CONTENT_PAGE_CAP: u32 = 10_000;

fn doc_show(engine: &Engine, params: DocShowDisplayParams) -> Result<DocumentDetail, CommandError> {
    if params.place_offset.is_some() && !params.places {
        return Err(CommandError::usage("--place-offset 要与 --places 一起使用"));
    }
    if params.places && !super::human_entry(engine.via) {
        return Err(CommandError::usage("导入位置只在命令行和桌面显示"));
    }
    let places = params
        .places
        .then(|| params.place_offset.unwrap_or_default());
    let (params, force_mask) = params.into_parts();
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let masked = display_mask(engine, &runtime, &session, force_mask)?;
    let mut detail = match places {
        Some(offset) => ingest::document_detail_with_places(&session, &params, offset),
        None => ingest::document_detail(&session, &params),
    }
    .map_err(ingest_error)?;
    // 解析摘要、处理链、可选内容页（D55 第 5 点）：内容按块分页，缺省 200，上限 10000。
    let imported_at = detail
        .first_provenance
        .as_ref()
        .map(|first| first.imported_at.as_str());
    let content = params.content.then_some((
        params.offset.unwrap_or(0),
        params.limit.unwrap_or(200).clamp(1, CONTENT_PAGE_CAP),
    ));
    let document = detail.document.document_id.as_str();
    let (parts, incomplete, has_unmasked_short) = if masked && content.is_some() {
        session
            .db
            .read(|view| {
                let mut parts = parse::detail_parts(view, document, imported_at, content)?;
                let mut incomplete = false;
                let mut has_unmasked_short = false;
                if let Some(page) = parts
                    .content
                    .as_mut()
                    .filter(|page| !page.blocks.is_empty())
                {
                    // 只用同一快照内当前代次的覆盖证明，不用第二次查询拼接原文与遮挡区间。
                    let spans =
                        crate::modules::extract::document_spans(view, document, page.generation)?;
                    for block in &mut page.blocks {
                        incomplete |= mask_content_block(block, |id, text| match &spans {
                            Some(spans) => {
                                let (projected, short) = spans.project(id, text);
                                has_unmasked_short |= short;
                                projected
                            }
                            None => Projection::closed().full(),
                        });
                    }
                }
                Ok((parts, incomplete, has_unmasked_short))
            })
            .map_err(|error| super::parse::parse_failure(parse::ParseError::Db(error)))?
    } else {
        (
            super::parse::doc_show_parts(engine, &session, document, imported_at, content)?,
            false,
            false,
        )
    };
    detail.parse = parts.parse;
    detail.chain = parts.chain;
    // `--content` 而没有生效的解析结果（暂不支持、失败、还没解析）时为空，渲染层说明原因。
    detail.content = parts.content;
    // 抽取一节（ADR-0039 D99 第 1 点）：状态、按类型的提及数、文档标签；从没排过抽取任务时为空。
    detail.extraction = session
        .db
        .read(|view| crate::modules::extract::document_extraction(view, document))
        .map_err(super::extract::store_failure)?;
    // 提示（切片 5，ADR-0036 D62 第 3 点、D63 第 5 点）：等待口令的任务数与本文档所在树里被暂缓的任务数；都没有时不出现。
    // “所在位置”由 `ingest::document_detail` 填（它读出处表）。
    detail.hints = session
        .db
        .read(|view| parse::document_hints(view, document))
        .map_err(|error| project_command_error(ProjectError::Db(error)))?;
    detail.read_as = session
        .db
        .read(|view| ingest::read_as_report::document(view, &session.id, document))
        .map_err(|error| ingest_error(error.into()))?;
    if masked {
        mask_document_summary(&mut detail.document);
        if let Some(entry) = &mut detail.first_provenance {
            mask_provenance(entry);
        }
        if let Some(notes) = &mut detail.notes {
            mask_note_origins(notes);
        }
        if let Some(location) = &mut detail.location {
            mask_text(&mut location.member_name);
            for container in &mut location.containers {
                mask_text(&mut container.name);
            }
        }
        if let Some(import_places) = &mut detail.import_places {
            for path in &mut import_places.places {
                mask_text(path);
            }
        }
        if let Some(parse) = &mut detail.parse {
            mask_optional_text(&mut parse.declared_extension);
            mask_optional_text(&mut parse.detected);
        }
    }
    if incomplete {
        engine.push_notices(vec![
            "部分内容无法核对敏感值覆盖，已整体遮挡相应的块或区间".into(),
        ]);
    }
    if has_unmasked_short {
        engine.push_notices(vec![
            "部分内容无法核对敏感值覆盖，正文仍有少于 4 个字符的短秘密值，仅在已识别区间遮挡"
                .into(),
        ]);
    }
    Ok(detail)
}

fn doc_provenance(
    engine: &Engine,
    params: DocProvenanceDisplayParams,
) -> Result<DocumentProvenance, CommandError> {
    let (params, force_mask) = params.into_parts();
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let masked = display_mask(engine, &runtime, &session, force_mask)?;
    let mut result = ingest::document_provenance(&session, &params).map_err(ingest_error)?;
    if masked {
        for entry in &mut result.provenance {
            mask_provenance(entry);
        }
    }
    Ok(result)
}

// ---------------------------------------------------------------------------------------------
// D153：仅改用于交付的副本；不改入库事实、筛选、排序或分页依据。
// ---------------------------------------------------------------------------------------------

fn mask_text(text: &mut String) {
    if !text.is_empty() {
        *text = MASK.into();
    }
}

fn mask_optional_text(value: &mut Option<String>) {
    if let Some(text) = value {
        mask_text(text);
    }
}

fn project_source(source: &mut Option<String>, automatic: bool) {
    if automatic {
        project_url(source);
    } else {
        // 用户写的来源是自由文本，不能借用下载地址的范围。
        mask_optional_text(source);
    }
}

fn project_url(value: &mut Option<String>) {
    if let Some(url) = value {
        let projected = Projection::value(url, EntityType::Url, &[]).full();
        if projected.masked {
            *url = projected.text.into_owned();
        }
    }
}

fn mask_batch_info(batch: &mut BatchInfo) {
    mask_optional_text(&mut batch.source);
    for root in &mut batch.roots {
        mask_text(root);
    }
}

/// 各条随手记的来源按出处的规则遮挡。
pub(super) fn mask_note_origins(notes: &mut [DocumentNote]) {
    for origin in notes.iter_mut().filter_map(|note| note.origin.as_mut()) {
        project_source(&mut origin.source, origin.source_auto);
    }
}

pub(super) fn mask_duplicate(duplicate: &mut DuplicateInfo) {
    mask_optional_text(&mut duplicate.first_file_name);
    project_source(&mut duplicate.first_source, duplicate.first_source_auto);
}

fn mask_import_report(report: &mut ImportReport) {
    mask_batch_info(&mut report.batch);
    // 图谱放不下的资料不写文件名，显示时改用文档 ID 称呼。
    let parsed = report
        .parse
        .as_mut()
        .and_then(|parse| parse.pipeline.as_mut());
    for run in parsed.into_iter().chain(report.pipeline.as_mut()) {
        for document in run
            .unpublished
            .iter_mut()
            .flat_map(|hint| &mut hint.documents)
        {
            document.file_name = None;
        }
    }
    if let Some(read_as) = &mut report.read_as
        && read_as.undo_command.take().is_some()
    {
        read_as.undo_unavailable = Some(no_command::HIDDEN.to_string());
    }
    if let Some(category) = &mut report.category {
        for document in &mut category.documents {
            mask_optional_text(&mut document.file_name);
        }
    }
    for item in &mut report.items {
        mask_text(&mut item.path);
        item.path_raw_b64 = None;
        // 重新导入的命令带着资料路径，遮挡之后没法照抄，不给；逐份重解析的命令只有 ID。
        if let Some(read_as) = &mut item.read_as
            && read_as
                .command
                .take_if(|command| command.starts_with("clairmap import "))
                .is_some()
        {
            read_as.command_unavailable = Some(no_command::HIDDEN.to_string());
        }
        if let Some(duplicate) = &mut item.duplicate_of {
            mask_duplicate(duplicate);
        }
    }
}

fn mask_document_summary(document: &mut DocumentSummary) {
    mask_optional_text(&mut document.first_file_name);
    project_source(&mut document.first_source, document.first_source_auto);
}

fn mask_provenance(entry: &mut ProvenanceEntry) {
    mask_optional_text(&mut entry.path);
    mask_optional_text(&mut entry.rel_path);
    mask_optional_text(&mut entry.file_name);
    project_source(&mut entry.source, entry.source_auto);
    project_url(&mut entry.origin_url);
    project_url(&mut entry.referrer_url);
    // 原始字节可能含同一敏感信息，不把遮挡占位符伪装成能再解码的 Base64。
    entry.zone_raw_b64 = None;
    entry.path_raw_b64 = None;
}

/// 仅在块文本能证明覆盖时使用对应区间。结构化属性没有相同的原始区间，逐字段保守遮挡；
/// `locator.member` 是成员块的文本副本时复用同一份投影。源字节坐标全部省略，否则翻页的相邻块也可能泄露端点。
fn mask_content_block(
    block: &mut ContentBlock,
    project: impl for<'a> FnOnce(&str, &'a str) -> Projected<'a>,
) -> bool {
    let mut incomplete = false;
    let same_member = matches!(block.kind, BlockKind::Member { .. })
        && block.locator.member.as_deref() == Some(block.text.as_str());
    if !block.text.is_empty() {
        let projected = project(&block.id, &block.text);
        incomplete = projected.incomplete;
        if projected.masked {
            block.text = projected.text.into_owned();
        }
    }
    block.locator.source_span = None;
    mask_optional_text(&mut block.locator.sheet);
    mask_optional_text(&mut block.locator.cell);
    if same_member {
        block.locator.member = Some(block.text.clone());
    } else {
        mask_optional_text(&mut block.locator.member);
    }
    match &mut block.kind {
        BlockKind::KeyValue { key } => mask_text(key),
        BlockKind::Metadata { name } => mask_text(name),
        BlockKind::Code { language } => mask_optional_text(language),
        BlockKind::Comment { author } => mask_optional_text(author),
        BlockKind::Revision { author, date, .. } => {
            mask_optional_text(author);
            mask_optional_text(date);
        }
        BlockKind::Image {
            ocr_profile,
            child_sha256,
            ocr_key,
            ..
        } => {
            mask_optional_text(ocr_profile);
            *child_sha256 = None;
            *ocr_key = None;
        }
        BlockKind::Paragraph
        | BlockKind::Heading { .. }
        | BlockKind::ListItem { .. }
        | BlockKind::Table { .. }
        | BlockKind::TableCell { .. }
        | BlockKind::TextLine
        | BlockKind::Notes
        | BlockKind::Member { .. }
        | BlockKind::QrCode => {}
    }
    incomplete
}

fn locate_read_error(error: ReadError) -> CommandError {
    use super::search::fixed_error;
    match error {
        ReadError::Usage => CommandError::usage("定位选择器或原字段 UTF-8 字节区间无效"),
        ReadError::Budget => CommandError::new(
            ErrorCode::Conflict,
            "定位超过单次读取预算，请缩小范围或稍后重试",
        ),
        ReadError::Sql(error) => fixed_error(DbError::Sql(error)),
        ReadError::StaleCursor => {
            CommandError::new(ErrorCode::Conflict, "定位的资料或图谱已变化，请从首页开始")
        }
    }
}

fn doc_locate(engine: &Engine, params: DocLocateParams) -> Result<Reply<DocLocate>, CommandError> {
    use super::search::{fixed_error, read_target, structured_error};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    const COMMAND: &str = "doc.locate";
    if !matches!(engine.via, Via::Cli | Via::Gui) && engine.mcp_access.is_none() {
        return Err(CommandError::new(ErrorCode::Denied, "此入口未开放原文定位"));
    }
    let request = location::validate(&params).map_err(locate_read_error)?;
    let mut target = read_target(engine, params.project.as_deref())?;
    let mut db = target.open_current(engine, super::search::upgrades_on_read(engine))?;
    target.check_migrations(&db)?;
    if params.block.is_some()
        && params.start.is_none()
        && params.limit.is_none()
        && params.cursor.is_none()
    {
        let result = db
            .read(|view| {
                Ok((|| {
                    let document = ingest::search_resolve_document(view, &params.document)
                        .map_err(ingest_error)?;
                    location::block_position(view, &target.project, &document, &request)
                        .map_err(locate_read_error)?
                        .ok_or_else(|| {
                            CommandError::new(ErrorCode::NotFound, "此文档或所选位置不可见")
                        })
                })())
            })
            .map_err(fixed_error)??;
        target.recheck()?;
        return Ok(Reply::ok(result));
    }
    let keys = target.keys()?;
    let ids = HmacIds::new(keys.id_key());
    let dir = target.dir();
    let previous = params
        .cursor
        .as_deref()
        .map(|text| structured::decode(&ids, COMMAND, text))
        .transpose()
        .map_err(structured_error)?;
    let writing = target.live_operation();
    let cancelled = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(2);
    let limit = params.limit.unwrap_or(8);
    db.deadline(deadline, Arc::clone(&cancelled))
        .map_err(fixed_error)?;
    target
        .registry
        .deadline(deadline, Arc::clone(&cancelled))
        .map_err(fixed_error)?;
    let read = target.registry.read(|global| {
        Ok(db.read(|view| {
            let result = (|| {
                let project_revision =
                    structured::revision(view).map_err(|e| fixed_error(DbError::Sql(e)))?;
                let global_revision =
                    structured::revision(global).map_err(|e| fixed_error(DbError::Sql(e)))?;
                if previous.as_ref().is_some_and(|c| {
                    c.project_revision != project_revision || c.global_revision != global_revision
                }) {
                    return Err(locate_read_error(ReadError::StaleCursor));
                }
                let document = ingest::search_resolve_document(view, &params.document)
                    .map_err(ingest_error)?;
                let binding = structured::selector_binding(
                    &ids,
                    COMMAND,
                    &target.project,
                    &(&document, &request),
                )
                .map_err(structured_error)?;
                if previous
                    .as_ref()
                    .is_some_and(|c| !c.matches_binding(binding))
                {
                    return Err(CommandError::usage("游标不属于此定位请求"));
                }
                let (data, next, graph) =
                    crate::modules::graph::with_snapshot(view, global, |snapshot| {
                        if previous
                            .as_ref()
                            .is_some_and(|c| c.graph != snapshot.generation)
                        {
                            return Err(ReadError::StaleCursor);
                        }
                        let start = previous
                            .as_ref()
                            .map_or_else(Position::default, |c| c.position.clone());
                        let scope = location::Target {
                            project: &target.project,
                            document: &document,
                            global,
                            dir: &dir,
                            keys: &keys,
                        };
                        let (data, next) =
                            location::locate(snapshot, &scope, &request, &start, limit)?;
                        Ok((data, next, snapshot.generation))
                    })
                    .map_err(locate_read_error)?;
                let Some(mut data) = data else {
                    return Err(CommandError::new(
                        ErrorCode::NotFound,
                        "此文档或所选位置不可见",
                    ));
                };
                data.next_cursor = next
                    .map(|position| {
                        structured::encode(
                            &ids,
                            COMMAND,
                            &Cursor {
                                v: 1,
                                binding,
                                graph,
                                project_revision,
                                global_revision,
                                position,
                            },
                        )
                    })
                    .transpose()
                    .map_err(structured_error)?;
                Ok(data)
            })();
            Ok(result)
        }))
    });
    target.registry.clear_deadline().map_err(fixed_error)?;
    db.clear_deadline().map_err(fixed_error)?;
    if cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline {
        return Err(locate_read_error(ReadError::Budget));
    }
    let data = read.map_err(fixed_error)?.map_err(fixed_error)??;
    if (previous.is_some() || data.next_cursor.is_some()) && (writing || target.live_operation()) {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            "有进行中的长操作；收尾后请从定位首页开始",
        ));
    }
    target.recheck()?;
    Ok(Reply::ok(data))
}
