//! 文件导入：文件与文件夹导入、内容哈希、批次与导入报告、出处、压缩包展开、监控目录（ING-*；设计见 ADR-0032）。
//!
//! 本切片（M1 切片 2）实现：把文件、文件夹或一段文字交给 clairmap，在**不解析文件内容**的前提下流式算出内容哈希、判重、
//! 加密写入对象存储（`infra::vault`）、记录批次与出处，并给出导入报告；中途被杀掉（或断电）后，重跑同一条命令就能接着导。
//!
//! # 表（项目库，前缀 `ing_`，迁移见 `migrations/0001_ingest.sql`）
//!
//! | 表 | 类 | 内容 |
//! |---|---|---|
//! | `ing_document` | S | 内容身份：`document_id`、`object_id`、`sha256`、`size`（同一内容一行） |
//! | `ing_object` | L | 本机对象文件事实：密钥 ID、密文大小 |
//! | `ing_batch` | S | 批次身份：种类（`import` / `note` / `expand`）、来源、重复策略 |
//! | `ing_batch_run` | L | 本机运行结果：状态（只存 `running` / `done`）、规范化请求、各项计数 |
//! | `ing_provenance` | S | 出处：每次“出现”一行，带批内序号 `ordinal`；切片 5 起可指向容器（`parent_document_id`、`relation`，迁移 0002） |
//! | `ing_item` | L | 批内条目结果：状态与原因码，续导据此跳过已完成的条目 |
//!
//! # 子模块与分工
//!
//! - `error`：[`IngestError`]，变体不含路径与名称类型；
//! - `content`：内容记录——哈希与对象 ID 的派生、对象的复用校验（[`prepare_bytes`]、[`plan_object`]）、
//!   同一事务里的文档、对象事实、出处与任务入队（[`record_content`]，导入流水线与随手记共用）；
//! - `request`：请求的校验与规范化（大小、来源、`--source-for`、glob、扩展名名单、资源上界）、根的解析、去重与嵌套、
//!   自身数据保护（路径与文件标识）、`request_key`（设计 6.1）；
//! - `walk`：迭代式深度优先遍历与过滤，产出带判定与原因码的条目（设计 6.2）；
//! - `file`：单个文件的有界读取、两遍路径、判重与复用、批内 `InFlight`、写前空间预检、`Zone.Identifier` 原始字节、
//!   错误分类（设计 6.4、6.7、6.9）；
//! - `pipeline`：遍历线程、并行读取与加密的工作线程、严格按遍历序分组提交的提交线程（设计 6.5、6.6、6.9、6.10）；
//! - `resume`：批次选择、互斥长操作、续导与崩溃恢复、收尾重算计数（设计 6.8）；
//! - `children`（切片 5 第 0 步冻结的接口）：容器展开出来的子文件成为文档——成员出处、`expand` 批次的懒建与收尾、
//!   “所在位置”的回溯与 `doc list --parent` 的查询（ADR-0036 D61；实现归第一波的子文件发布轨道，现在都是占位）；
//! - `report`：批次列表、导入报告、文档列表、详情与出处（只读）；
//! - `check`：对象存储与库的一致性检查（孤儿、缺失、损坏；设计 4.4）；
//! - `fault`（只在测试构建里）：故障注入计划，覆盖设计 6.8 的崩溃点表；
//! - `store`（私有）：全部 `ing_` 表的 SQL。
//!
//! 本文件固定公开接口、常量与类型，调用方（命令层、随手记）据此对接。
//!
//! # 命令层的约定
//!
//! - `run_import` 不写全局链：根在本机数据之内时返回 [`IngestError::Denied`]（`error_class = own_data`），由命令层调用
//!   `record_denied` 在全局链记 `denied` 事件（target 是项目 ID）；归档项目的拒绝由取会话的函数
//!   （`open_session_for_write_as`）记；
//! - 密钥目录由命令层放进请求（[`ImportRequest::with_key_dir`]），核心据此把密钥目录与数据目录一起排除在资料之外；
//! - 进度回调在提交线程里调用，不含路径与名称。
//!
//! # 红线
//!
//! 导入阶段只读字节：不识别、不解析、不展开任何文件内容（红线 2）；唯一的例外是 Windows 上的 `Zone.Identifier` 下载来源流：
//! 核心在边界上读它的原始字节并按纯字符串规则解析（D31，红线 2 的唯一例外，见 `file.rs`；解析函数在平台层）。
//! 资料里的路径、文件名、来源、URL 与内容不进审计、日志与错误信息（红线 1）；全部写入走 `Db::write` / `begin_op`，没有无审计的事务（红线 5）；跨表引用都是文本 ID（红线 6）。

mod check;
mod children;
mod content;
mod deletion;
mod error;
#[cfg(test)]
mod fault;
mod file;
pub(crate) mod kept_category;
mod lifecycle;
#[allow(unused_imports)]
mod parse_input;
mod pipeline;
mod read_as;
pub(crate) mod read_as_report;
mod report;
mod request;
mod resume;
mod search_facts;
mod store;
mod upload;
pub(crate) use deletion::{
    RemovalPlan, advance_epoch, file_removal, gc_candidates, quota_document_len, removal_plan,
    retire_visibility,
};
pub(crate) use lifecycle::document_arrival_hlcs;
#[cfg(test)]
pub(crate) use lifecycle::visibility_fixture;
pub(crate) use lifecycle::{
    DocumentVisibility, current_documents, document_visibility, legacy_model_revision_documents,
    origin_retired_at, origin_retired_since,
};
pub(crate) use search_facts::*;
mod places;
pub(crate) use places::ImportPlaceIndex;
#[cfg(test)]
mod tests;
mod walk;

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::{
    BatchList, BatchListParams, BatchShowParams, DocListParams, DocProvenanceParams, DocShowParams,
    DocumentDetail, DocumentList, DocumentProvenance, ImportParams, ImportReport,
};

use crate::infra::db::{Migration, ModuleMigrations, Query, SqlError, TableClass, TableSpec};
use crate::modules::project::{ProjectError, ProjectSession, ProjectState};

/// 状态、原因码等字符串取值的常量（契约里这些字段是字符串，核心用这里的常量产生与比较，不手写字面量）。
pub(crate) use clairmap_contracts::ingest::codes;

#[allow(unused_imports)]
pub(crate) use self::children::{
    ChildInput, ChildRecorded, ChildSpec, ExpandBatch, count_children, document_location,
    expand_batch_id, finish_expand_batch, list_children, member_provenance_id, provenance_paths,
    record_children,
};
#[allow(unused_imports)]
pub(crate) use self::content::{
    ContentContext, DOCUMENT_ID_PREFIX, FileOrigin, ItemIds, ObjectPlan, ObjectState,
    PROVENANCE_ID_PREFIX, Prepared, ProvenanceKind, Recorded, document_id_of, file_item_ids,
    hlc_wall_ms, note_item_ids, plan_object, prepare_bytes, prepare_bytes_with, record_content,
    request_key, sha256_hex, stored_len_for,
};
#[allow(unused_imports)]
pub(crate) use self::error::IngestError;
#[cfg(test)]
pub(crate) use self::fault::{Effect, Fault, FaultPlan};
/// 解析模块取数的两个公开查询（ADR-0035 D54 第 7 点）：文档的输入对象与最早出处的扩展名、文档是不是随手记。
#[allow(unused_imports)]
pub(crate) use self::parse_input::{
    DocumentOrigin, ParseInput, document_origin, extension_of, parse_input, retained_input,
};
pub(crate) use self::read_as::{
    Reparse, TABLE_HINT, next_reads_as_table, reads_as_table, reparse, reparse_refused, revertible,
    waiting_consent,
};
/// HLC → RFC 3339 文本（处理链与导入报告同一写法；解析模块用）。
#[allow(unused_imports)]
pub(crate) use self::report::{navigation_batch_starts, rfc3339_hlc};
/// 来源说明的统一规则（ING-006）：导入的 `--source` 与随手记的 `--source` 共用同一个函数，规则只有一份。
#[allow(unused_imports)]
pub(crate) use self::request::{SOURCE_MAX_CHARS, normalize_source};
pub(crate) use self::request::{allowed_roots, check_allowed_roots};
pub(crate) use self::upload::run_upload;

// ---------------------------------------------------------------------------------------------
// 常量（设计第 17 节末尾；原因码在契约的 `codes`）
// ---------------------------------------------------------------------------------------------

/// 不超过这个长度（4 MiB）的文件只读一遍：读进内存算哈希，再判重与写入；更大的文件第一遍流式算哈希，第二遍加密并重算校验。
pub(crate) const INLINE_MAX: usize = 4 * 1024 * 1024;
/// 一个组事务最多提交的条目数。
pub(crate) const GROUP_MAX_ITEMS: usize = 256;
/// 一个组事务最长攒多久（毫秒）。
pub(crate) const GROUP_MAX_MS: u64 = 300;
/// 重排缓冲的窗口：已派发而尚未提交的条目数上限。
pub(crate) const WINDOW: usize = 16_384;
/// 重排缓冲的窗口按估算字节数的上限（32 MiB）：窗口里每个条目带着好几份路径文本（打开用的、出处用的、展示用的），
/// 路径长时一项就是几 KB 到几十 KB，只按条目数限界的话内存会按路径长度放大。超过它遍历线程等待；单个条目总是放得进（窗口至少有一项）。
pub(crate) const WINDOW_BYTES: usize = 32 * 1024 * 1024;
/// 被跳过的**文件**条目最多持久化的条数，超出的只计数（`omitted_skipped`）。
pub(crate) const SKIPPED_ITEMS_CAP: u64 = 50_000;
/// 导入开始时清扫 `staging/` 里这么久没动过的暂存文件（先 `try_lock` 成功才删）。
///
/// 写入者进程死了，操作系统立即释放暂存文件上的锁，所以“拿得到锁”就证明没有写入者；这个修改时间门槛只是第二道防线，
/// 保护“发布前释放锁到 `hard_link` 之间”那几毫秒的窗口（Windows 上重试最多约 0.9 秒），取 60 秒绰绰有余。
/// 被杀之后立即重跑同一条命令，上一次的半截暂存文件在一分钟之后的下一次导入里就被清掉，不会长期占着磁盘。
pub(crate) const STAGING_STALE: Duration = Duration::from_secs(60);
/// 对象存储自己的读写（暂存、发布）连续失败多少个条目（按遍历序，中间没有任何成功或别的结果）就升级为致命错误
/// （`error_class = storage_io`）：权限、磁盘故障这类问题不会因为再试下一个文件而好转，继续只会把整批都记成失败。
/// 只有 `VaultError::Io` 计入；源文件读取失败、占用（`locked`）、空间不足都不计入，任何一个成功或非存储类的结果把计数清零。
pub(crate) const STORAGE_IO_ABORT_STREAK: u32 = 64;
/// 遍历的最大目录深度（实现上限，超出记 `skipped(too_deep)`）。
pub(crate) const MAX_DEPTH: usize = 256;
/// 单个目录最多处理的条目数（排序占内存的上界），超出的目录记 `skipped(dir_too_large)`。
pub(crate) const MAX_DIR_ENTRIES: usize = 2_000_000;
/// 续导时复核对象的最近已完成条目数。
pub(crate) const RESUME_RECHECK: u32 = 2048;
/// 新对象写入前预检可用空间时保留的余量（字节）。
pub(crate) const SPACE_RESERVE: u64 = 64 * 1024 * 1024;
/// 超过这么多秒没有读到任何字节的在读文件算“卡住”，进度里只给计数。
pub(crate) const STALL_SECS: u64 = 60;
/// 存进库里的路径的最大长度：Windows 为 32,768 个 UTF-16 单元，超出的记 `skipped(path_too_long)`。
#[cfg(windows)]
pub(crate) const MAX_PATH_STORED: usize = 32_768;
/// 存进库里的路径的最大长度：Unix 为 4096 字节，超出的记 `skipped(path_too_long)`。
#[cfg(not(windows))]
pub(crate) const MAX_PATH_STORED: usize = 4096;

/// 导入报告里每种状态最多列出的条目数的缺省值。
pub(crate) const DEFAULT_MAX_ITEMS: u32 = 100;
/// `max_items` 的上限。
pub(crate) const MAX_ITEMS_CAP: u32 = 10_000;
/// 自动选择的并行读取线程数的上限（机械盘上线程过多反而更慢）。
pub(crate) const DEFAULT_IO_THREADS_MAX: usize = 4;
/// `import.io_threads` 钳制的范围。
pub(crate) const IO_THREADS_RANGE: std::ops::RangeInclusive<usize> = 1..=32;
/// 数据库忙（等写锁或提交超过 `busy_timeout`）后继续重试的总期限：组提交、收尾与开批次的第一个事务共用。
///
/// 多个导入进程并行写同一个项目时，SQLite 的忙处理器不公平，某个进程的组事务可能连续等不到写锁；备份软件、杀毒软件也会长时间占住库文件。
/// 所以不能只重试几次就放弃：在这个期限内带抖动退避持续重试，等待期间照常发进度事件；期限到了才以 `error_class = db_busy` 中止，
/// 已提交的各组保留，批次留在可续状态，重跑同一条命令即续导（命令层映射为可重试的 `CONFLICT`）。
pub(crate) const BUSY_RETRY_DEADLINE: Duration = Duration::from_secs(5 * 60);
/// 忙重试的退避起点（毫秒）；每次翻倍，直到 [`BUSY_BACKOFF_CAP_MS`]。实际等待在 `[退避/2, 退避]` 之间取（抖动），避免几个进程步调一致地再次撞上。
pub(crate) const BUSY_BACKOFF_START_MS: u64 = 50;
/// 忙重试的退避上限（毫秒）。
pub(crate) const BUSY_BACKOFF_CAP_MS: u64 = 1_000;

/// 批次选择（续导的并发竞争）最多重试的轮数。
pub(crate) const SELECT_ROUNDS: usize = 3;

// ---------------------------------------------------------------------------------------------
// 迁移与表登记
// ---------------------------------------------------------------------------------------------

/// 本模块在项目库里的表与类别。表还没发布，同步类别现在定死：
/// 文档、批次、出处是 S 类（同步）；对象事实、运行结果、条目是 L 类（本机状态，不同步，不随项目导出）。
const PROJECT_TABLES: &[TableSpec] = &[
    TableSpec::table("ing_document", TableClass::S),
    TableSpec::table("ing_object", TableClass::L),
    TableSpec::table("ing_batch", TableClass::S),
    TableSpec::table("ing_batch_run", TableClass::L),
    TableSpec::table("ing_provenance", TableClass::S),
    TableSpec::table("ing_item", TableClass::L),
    TableSpec::table("ing_doc_lifecycle", TableClass::L),
    TableSpec::table("ing_gc_pending", TableClass::L),
    TableSpec::table("ing_child_suppression", TableClass::S),
];

/// 项目库里的文件导入模块迁移（模块键 `ing`）。
pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "ing",
    tables: PROJECT_TABLES,
    steps: &[
        Migration {
            version: 1,
            name: "ingest",
            sql: include_str!("migrations/0001_ingest.sql"),
        },
        Migration {
            version: 2,
            name: "children",
            sql: include_str!("migrations/0002_children.sql"),
        },
        Migration {
            version: 3,
            name: "streams",
            sql: include_str!("migrations/0003_streams.sql"),
        },
        Migration {
            version: 4,
            name: "lifecycle",
            sql: include_str!("migrations/0004_lifecycle.sql"),
        },
        Migration {
            version: 5,
            name: "read_as",
            sql: include_str!("migrations/0005_read_as.sql"),
        },
        Migration {
            version: 6,
            name: "restored",
            sql: include_str!("migrations/0006_restored.sql"),
        },
    ],
};

// ---------------------------------------------------------------------------------------------
// 请求、进度与结果的类型
// ---------------------------------------------------------------------------------------------

/// 项目状态探针：读项目在全局注册表里的当前状态（命令层包一层 `project::registry_state`，核心拿不到全局库）。
///
/// 导入在 `begin_op` 登记长操作之后调用它复核一次：读到 `Active` 才继续；`Archived`（开始导入之后、登记之前被并发归档）以
/// `Denied(project_archived)` 拒绝，其余状态以 `Conflict` 拒绝。登记在前、复核在后，归档与导入的检查—执行竞态就收窄到
/// 归档自己的“看有没有存活的导入”与“提交归档”之间（见 `project::set_archived`）。
#[derive(Clone)]
pub(crate) struct StateProbe(Arc<dyn Fn() -> Result<ProjectState, ProjectError> + Send + Sync>);

impl StateProbe {
    /// 由闭包构造。
    // 命令层接入（把 `project::registry_state` 包成探针放进导入请求）之前只有测试使用
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn new(
        probe: impl Fn() -> Result<ProjectState, ProjectError> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(probe))
    }

    /// 读一次状态。
    pub(crate) fn state(&self) -> Result<ProjectState, ProjectError> {
        (self.0)()
    }
}

impl fmt::Debug for StateProbe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StateProbe")
    }
}

/// 一次导入请求：命令参数加上有效的配置值（命令层把 `--project` 以外的参数原样放进 `params`，把读到的 `import.*` 配置放进 `config`；
/// 命令行选项优先于配置：列表取并集、`skip_hidden` 取“或”）。校验与规范化（包括 `request_key`）在请求校验里做，不在这里。
#[derive(Debug, Clone)]
pub(crate) struct ImportRequest {
    /// 命令参数。
    pub(crate) params: ImportParams,
    /// 有效的导入配置。
    pub(crate) config: ImportConfig,
    /// 密钥目录：命令层从运行时取得，放进请求里让核心把它与数据目录一起排除在资料之外（自身数据保护，ING-002）。
    /// 没有给时只保护数据目录。
    pub(crate) key_dir: Option<PathBuf>,
    /// 项目状态探针：登记长操作之后复核项目没有被并发归档或删除；没有给时不复核（见 [`StateProbe`]）。
    pub(crate) state_probe: Option<StateProbe>,
    /// MCP 允许的规范目录；None 表示普通本机导入。
    pub(crate) allowed_roots: Option<Vec<PathBuf>>,
    /// 故障注入计划（只在测试构建里存在，随流水线传给工作线程，不用全局状态）。
    #[cfg(test)]
    pub(crate) fault: Option<Arc<FaultPlan>>,
}

impl ImportRequest {
    /// 由命令参数与有效配置构造。
    pub(crate) fn new(params: ImportParams, config: ImportConfig) -> Self {
        Self {
            params,
            config,
            key_dir: None,
            state_probe: None,
            allowed_roots: None,
            #[cfg(test)]
            fault: None,
        }
    }

    /// 带上密钥目录（自身数据保护要用它）。
    pub(crate) fn with_key_dir(mut self, key_dir: PathBuf) -> Self {
        self.key_dir = Some(key_dir);
        self
    }

    /// 带上项目状态探针：命令层给出它，导入登记长操作之后就会复核项目没有被并发归档（PRJ-006）。
    // 命令层接入之前只有测试使用
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn with_state_probe(mut self, probe: StateProbe) -> Self {
        self.state_probe = Some(probe);
        self
    }
}

/// 导入进行到哪个阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// 正在枚举文件。
    Scanning,
    /// 续导：正在跳过上次已经完成的条目（`done` 是已确认的个数）。
    Resuming { done: u64 },
    /// 正在读取、加密、写入。
    Importing,
    /// 正在收尾（重算计数、置完成）。
    Finishing,
}

/// 进度事件：核心每 250 ms 与每组提交后发一次。**不含路径或名称**，只有计数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Progress {
    pub(crate) batch_id: String,
    pub(crate) phase: Phase,
    /// 已枚举的文件数。
    pub(crate) files_seen: u64,
    /// 已提交的条目数。
    pub(crate) completed: u64,
    /// 已读取处理的字节数。
    pub(crate) bytes_done: u64,
    /// 超过 [`STALL_SECS`] 秒没有读到任何字节的在读文件数（网络盘或 FUSE 卡住时提示）。
    pub(crate) stalled: u32,
}

/// 一次导入的结果：报告（`import` 与 `batch show` 共用同一个契约类型）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ImportOutcome {
    /// 导入报告。
    pub(crate) report: ImportReport,
}

impl ImportOutcome {
    /// 命令的结果集是否 `PARTIAL`：存在失败条目，或命中了限额。
    pub(crate) fn is_partial(&self) -> bool {
        self.report.counts.failed > 0 || !self.report.limits_hit.is_empty()
    }
}

/// 一致性检查的深度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// 只有测试构造：doctor 接入一致性检查时使用（切片 11）
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum Depth {
    /// 对全部文档做便宜的检查（对象在、头部合法、长度吻合）。
    Quick,
    /// 逐个对象完整解密校验，并核对 SHA-256 与大小。
    Deep,
}

/// 一致性检查的结果（对象存储与 `ing_document` 对账）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ConsistencyReport {
    /// 检查的文档数。
    pub(crate) documents: u64,
    /// 对象文件在盘上、库里没有对应文档的个数（崩溃遗留，无害）。
    pub(crate) orphans: u64,
    /// 库里有文档而对象文件缺失的文档 ID。
    pub(crate) missing: Vec<String>,
    /// 对象文件在，但损坏、被截断或与记录不符的文档 ID。
    pub(crate) damaged: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// 公开接口（设计第 17 节）
// ---------------------------------------------------------------------------------------------

/// 导入：校验请求，选择或新建批次，遍历、读取、加密、提交，收尾并返回报告。重跑同一个请求续导上次中断的批次。
/// `progress` 是进度回调（`Send + Sync`，事件不含路径与名称，在提交线程里调用）。
///
/// 错误：根在本机数据之内是 `Denied(own_data)`（命令层记全局链）；没有任何可用的根是 `NotFound`；参数问题是 `Usage`；
/// 同一批次正在另一个进程里运行是 `Conflict`；磁盘写满、项目目录不见、数据库忙（重试耗尽）等致命错误中止导入，
/// 已提交的各组保留，批次留在可续状态，重跑同一条命令即续导。
pub(crate) fn run_import(
    session: &ProjectSession,
    request: &ImportRequest,
    progress: &(dyn Fn(Progress) + Send + Sync),
) -> Result<ImportOutcome, IngestError> {
    resume::run_import(session, request, progress)
}

/// 批次列表（只读）：缺省只列 `import`，`running` 而没有存活的导入进程显示为 `interrupted`。
pub(crate) fn batch_list(
    session: &ProjectSession,
    params: &BatchListParams,
) -> Result<BatchList, IngestError> {
    report::batch_list(session, params)
}

/// 一个批次的报告（只读，`batch show`）：分页、按状态过滤；批次 ID 接受完整 ID、前缀、随机后缀（至少 8 个字符）与 `@last`。
pub(crate) fn batch_report(
    session: &ProjectSession,
    params: &BatchShowParams,
) -> Result<ImportReport, IngestError> {
    report::batch_report(session, params)
}

/// 文档列表（只读）。
pub(crate) fn document_list(
    session: &ProjectSession,
    params: &DocListParams,
) -> Result<DocumentList, IngestError> {
    report::document_list(session, params)
}

/// 在调用方的读快照内列文档。若调用方给出筛选条件，先过滤再分页（ADR-0043 D136）。
pub(crate) fn document_list_with(
    view: &Query<'_>,
    params: &DocListParams,
    keep: Option<&dyn Fn(&str) -> bool>,
) -> Result<DocumentList, IngestError> {
    report::document_list_with(view, params, keep)
}

pub(crate) fn document_page_info(
    params: &DocListParams,
) -> Result<clairmap_contracts::ingest::PageInfo, IngestError> {
    Ok(clairmap_contracts::ingest::PageInfo {
        offset: params.offset.unwrap_or(0),
        limit: report::page_limit(params.limit, DEFAULT_MAX_ITEMS)?,
        total: 0,
    })
}

pub(crate) fn document_list_page(
    view: &Query<'_>,
    states: Vec<(String, Option<String>)>,
    page: clairmap_contracts::ingest::PageInfo,
) -> Result<DocumentList, IngestError> {
    report::document_list_page(view, states, page)
}

/// 项目统计里导入一侧的数（ADR-0043 D136）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DocumentTotals {
    /// 文件数（首次出处不是随手记的文档）。
    pub(crate) files: u64,
    /// 随手记数。
    pub(crate) notes: u64,
    /// 明文大小之和（字节）。
    pub(crate) total_size: u64,
    /// 文件与文件夹导入的批次数。
    pub(crate) batches: u64,
}

/// 项目统计里导入一侧的数（只读）。
pub(crate) fn document_totals(view: &Query<'_>) -> Result<DocumentTotals, SqlError> {
    report::document_totals(view)
}

/// 一个文档的详情（只读）：摘要、对象信息与首次出处。
pub(crate) fn document_detail(
    session: &ProjectSession,
    params: &DocShowParams,
) -> Result<DocumentDetail, IngestError> {
    report::document_detail(session, params, None)
}

pub(crate) fn document_detail_with_places(
    session: &ProjectSession,
    params: &DocShowParams,
    offset: u64,
) -> Result<DocumentDetail, IngestError> {
    report::document_detail(session, params, Some(offset))
}

/// 一个文档的全部出处（只读）。
pub(crate) fn document_provenance(
    session: &ProjectSession,
    params: &DocProvenanceParams,
) -> Result<DocumentProvenance, IngestError> {
    report::document_provenance(session, params)
}

/// 对象存储与库的一致性检查（对账：孤儿、缺失与损坏；`Quick` 只做便宜的检查，`Deep` 逐个解密校验并核对哈希与大小）。
// 命令层的一致性检查入口随 doctor 接入（切片 11）；现在只有测试使用。只服务于它的 `check`、`Vault::verify_digest`、`scan_ids` 也随它放行
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn consistency(
    session: &ProjectSession,
    depth: Depth,
) -> Result<ConsistencyReport, IngestError> {
    check::consistency(session, depth)
}

/// 测试辅助：开好的临时项目与会话（只在测试构建里存在，随手记与命令层的测试复用）。
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use self::tests::support as test_support;
