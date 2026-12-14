//! 存储与审计的静态规则（ARC-005、ARC-009、LOG-003；ADR-0027 第 8 条、ADR-0028 第 8 条）。
//!
//! 约定：每个业务模块有一个模块键（audit → aud），它的表、索引、触发器与视图都以 `<键>_` 开头；
//! infra 用 `sys_`、`job_`。于是“模块 A 直接读写模块 B 的表”可以用文本扫描发现：
//! A 的 SQL 里出现 B 的前缀标识符。
//!
//! 规则（规则号出现在每条报错里）：
//!
//! - R1 跨模块表引用：模块的 SQL 只能引用本模块前缀的表；`sys_`、`job_` 只有 infra 自己可以引用；
//!   infra 不得引用业务模块的表；`report` 暂无表前缀，不得出现任何表引用。业务模块里整串恰为
//!   别的模块已登记表名的字符串字面量（`const T: &str = "aud_event"` 再拼进 SQL）同样算引用。
//! - R2 DDL 名称前缀：`CREATE TABLE / INDEX / TRIGGER / VIEW` 的名称与 `ALTER TABLE … RENAME TO` 的新名称
//!   必须带本模块前缀；加引号的名称（`"带 空格"`、`'单引号'`）照样检查。
//! - R3 rusqlite 只出现在 `infra/db`（ADR-0028 第 8 条、storage.md）；业务模块的 `store` 也不例外，
//!   业务写入只经 `Tx`，读取只经 `Query`。
//! - R5 禁止 `AUTOINCREMENT`；整数主键（`INTEGER … PRIMARY KEY` 列，或表级单列主键指向 INTEGER 列）
//!   只允许 `aud_event.seq` 与 `sch_block_map.rid`。
//! - R6 事务控制（SQL 的 BEGIN / COMMIT / END / ROLLBACK / SAVEPOINT，与 `.transaction(`、`.savepoint(`、
//!   `Transaction::new(` 等调用）只在 `infra/db`；触发器的 `BEGIN … END` 不算。
//! - R7 `impl Auditor for` 只在 `modules/audit`（含它的测试代码），测试代码里也不例外；`use … Auditor as X`
//!   的别名与宏里的 `$crate::…::Auditor` 路径同样识别；`modules/audit` 之外不得定义以 Auditor 结尾的类型
//!   （只有 `infra/db` 里的 `trait Auditor` 自己除外）；任何地方都不得出现 Noop、Null、Disabled、Skip、
//!   Silent、Fake 等加 Auditor 的命名。
//! - R8 配置契约（`clairmap-contracts` 的 `config*.rs`、`clairmap-core/src/config.rs`）里不得出现审计开关：
//!   字段名、类型名与 serde 名里出现 audit、journal、trail 即报错。测试代码免检，这样反向测试
//!   （“`audit` 键必须被拒绝”）可以写在配置文件自己的测试模块里。
//! - R11 导入、随手记与解析模块不直接访问文件系统（ADR-0032、ADR-0034）：`modules/ingest`、`modules/note`、`modules/parse`
//!   （`parse.rs` 与 `parse/` 目录两种写法）的非测试代码不得出现 `std::fs`
//!   （含 `use std::{fs, …}` 与别名）、`fs::` 开头的路径、`File`（`File::open`、类型标注、`use`、`impl … for File`；
//!   枚举变体 `EntryType::File` 不算）、`OpenOptions`、`BufReader`、`read_to_end`、`read_to_string`，也不得对 `Path`
//!   调用 `exists`、`is_file`、`is_dir`、`is_symlink`、`metadata`、`symlink_metadata`、`canonicalize`、`read_link`、`read_dir`、
//!   `try_exists`（方法调用 `.exists(`、路径调用 `Path::exists(` 与别名都算）；也不得启动子进程：`std::process`
//!   （含 `use std::{process, …}` 与 `process::` 开头的路径）与 `Command` 在这两个模块里没有合法用途（打开外部程序、
//!   `xdg-open`、Shell 命令都是它们）；只有 `std::process::id()`（读本进程编号，不启动任何东西）可以用。源文件的访问只经 `clairmap_platform::source`，由它统一做“不跟随链接、打开后复核”。
//!   Zone.Identifier 的解析另有一条范围更大的规则（D31，用户 2026-11-30 批准的红线 2 例外，ADR-0032），**对 `crates/` 下除
//!   `clairmap-platform/src/source.rs`（或 `source/`）与测试代码之外的全部 `.rs`** 生效，不只是导入与随手记：
//!   `parse_zone_identifier` 只准出现在 `clairmap-core/src/modules/ingest/file.rs` 的非测试代码里，并且恰好一处调用
//!   （整个核心的唯一调用点，它同时保存原始字节作为证据；`use … as 别名` 把它藏起来同样报错，`use` 导入本身不算调用）；
//!   `zone_identifier`（读取加解析的组合函数，会丢掉原始字节）与 `sanitize_zone_value` 在平台层之外的非测试代码里一律
//!   禁止（`file.rs` 也不例外）。测试代码不受限。
//! - R12 转码与网络类型的位置（ADR-0032；ADR-0035 D52 第 2 点）：`encoding_rs` 只准出现在 `clairmap-core/src/text.rs` 与
//!   `clairmap-worker/src/kinds/text/encoding.rs`（任何 crate 的其他 `.rs` 文件，含测试，都不行；worker 一侧是文本类文档的编码识别与
//!   流式解码，核心一侧是输入转码与终端安全显示）；`clairmap-platform/src/source.rs`（或 `source/` 目录）不得引用 `std::net`、套接字类型与 HTTP / URL 类
//!   crate（reqwest、ureq、hyper、http、url、curl、isahc、surf、attohttpc、h2 等，见 `NETWORK_CRATES`）。Zone.Identifier
//!   里的 URL 只当字符串，从不打开、拼接或访问（红线 3）。
//! - R13 核心不启动子进程（ADR-0034）：`crates/clairmap-core/` 的非测试代码不得出现 `std::process::Command`：`process::Command`
//!   路径（含 `std::process::Command`）、`process::{…, Command}` 分组导入、`process::*` 通配导入、`std::process as 别名`。
//!   核心启动的子进程只有沙箱 worker，经平台层的 `sandbox::launch`。`std::process::id()`、`ExitCode` 等不受影响。
//!   已知盲区：别的 crate 再导出的 `Command`（`use some_crate::Command`）、宏展开出来的调用、分组里给 `self` 起别名
//!   （`use std::process::{self as p};` 之后的 `p::Command`）。
//! - R14 沙箱启动与自施加的调用点（ADR-0034 第 5、7 节）：`clairmap_platform::sandbox::launch` 与 `launch_unconfined` 只准在
//!   `clairmap-core/src/infra/sandbox/`（或 `infra/sandbox.rs`）的非测试代码里出现，且那里不得用 `pub use` 再导出它们；
//!   `sandbox::confine` 的函数（`first_line`、`lock_down`、`list_fds`、`fd_self_check`、`path_self_check`、`net_self_check`、
//!   `probe_roots`、`exit_reserved`）只准在 `crates/clairmap-worker/` 里出现。识别 `sandbox::launch`、`confine::lock_down`
//!   这样的路径、`sandbox::{…launch…}` 与 `confine::{…lock_down…}` 分组导入，以及会藏起调用的 `sandbox::*`、`confine::*`
//!   通配导入与 `sandbox as`、`confine as` 别名。平台 crate 自己与测试代码不受检。已知盲区：按名字认，不做名字解析——
//!   别的模块也叫 `sandbox` 且有 `launch` 函数会误报（核心的 `infra::sandbox` 没有，见实施计划第 2.4 节）；
//!   `use clairmap_platform::sandbox::launch as start` 这种对函数本身起别名在 `use` 行就被拦下，但经第三个模块再导出
//!   （`infra/sandbox` 以外用 `pub(crate) fn` 包一层转调）看不出来，要靠评审。
//! - R15 网络类型只在语义分析模块（ADR-0041、D107）：`clairmap-core` 与 `clairmap-cli` 里，除 `clairmap-core/src/modules/llm/`
//!   （或 `modules/llm.rs`）之外的全部 `.rs`，含测试代码，不得引用 `std::net`、套接字与地址类型、HTTP / URL / TLS 类 crate
//!   （`NETWORK_CRATES` 加 `ring`、`webpki`、`webpki_roots`、`rustls_pki_types`、`rustls_native_certs`）。出机只有一条路：
//!   `modules/llm` 的出机闸门。worker 与平台 crate 的沙箱自检（向保留地址发一次连接，确认网络已被切断）不在此列，
//!   它们由 R12、R14 与沙箱矩阵管。已知盲区：经 `llm` 模块再导出的类型（`pub use … TcpStream`）要靠 R4 的“store 私有”
//!   之外的评审；`llm` 模块的公开接口里不放网络类型。
//! - R0 `xtask-allow` 豁免标记本身不合规（缺理由，或豁免了不能豁免的规则）。
//!
//! R11、R12、R13、R14、R15 是安全红线，**没有逃生口**（`xtask-allow` 只能豁免 R1）。
//!
//! R4（`pub mod store` 与 `pub use store`）在 `arch.rs` 里，与已有的 store 私有检查合并。
//!
//! 测试代码：`#[cfg(test)] mod x { … }` 块、`tests.rs`、`*_tests.rs`、`tests/` 下的文件，
//! 以及被 `#[cfg(test)] mod x;` 声明的文件。只有两处用到这个区分：infra/db 的测试代码免检 R1、R2、R5
//! （数据库层的测试要把任意 SQL 交给 SQL 守卫），业务模块的测试代码照常检查；R8 不检查测试代码。
//! R3、R6、R7 对测试代码一视同仁。
//!
//! 扫描文本而不是解析语法：Rust 源码先抹掉注释，SQL 取自字符串字面量（只看像 SQL 的）与 `.sql` 文件，
//! SQL 里的注释与单引号字符串内容也先抹掉，见 `scan.rs`。规则宁可偶尔误报也不漏报。
//!
//! # 误报时的逃生口：`xtask-allow`
//!
//! R1 按标识符前缀判断，所以业务模块里的列名 `job_id`、`ext_id` 之类会被当成表名，含 SELECT / UPDATE 等英文词的
//! 提示文案也可能被当成 SQL。优先改名或改写；确实无法避免时，在**同一行或上一行**写一条注释：
//!
//! ```text
//! // xtask-allow(R1): job_id 是任务引用的列名，不是 infra 的表
//! -- xtask-allow(R1): 同上（SQL 文件里用 -- 注释）
//! ```
//!
//! 跨多行的字面量，标记写在违规所在行、它的上一行，或字面量起始行、起始行的上一行都行。
//! 规则：只有 R1 可以豁免（R2、R3、R5、R6、R7、R8、R11、R12、R13、R14、R15 是安全与存储红线，没有逃生口）；理由必填；
//! 标记必须写在注释里。缺理由或豁免了别的规则，报 R0。

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Context, Result};
use regex::Regex;

use crate::scan::{clean_sql, line_at, scan_rust, source_line_at};

/// 核心引擎源码目录（相对工作区根，`/` 分隔）。
const CORE_SRC: &str = "crates/clairmap-core/src/";

/// 配置契约文件（LOG-003 的“没有审计开关”扫描它；缺了它整个检查就没有意义，所以找不到时报错）。
const CONFIG_CONTRACT: &str = "crates/clairmap-contracts/src/config.rs";

/// R8 要扫描的配置文件：契约 crate 里的 `config*.rs`（配置结构、`config` 命令的参数与输出），
/// 以及核心引擎的配置键注册表 `config.rs` / `config/`。`commands/config.rs` 是命令实现，
/// 本来就要调用审计接口，不在其内。
fn is_config_file(path: &str) -> bool {
    if let Some(rest) = path.strip_prefix("crates/clairmap-contracts/src/") {
        return !rest.contains('/') && rest.starts_with("config") && rest.ends_with(".rs");
    }
    path.strip_prefix(CORE_SRC)
        .is_some_and(|rest| rest == "config.rs" || rest.starts_with("config/"))
}

/// 唯一允许用 `xtask-allow` 豁免的规则。R2、R3、R5、R6、R7、R8、R11、R12、R13、R14、R15 是安全与存储红线。
const ALLOWABLE_RULES: &[&str] = &["R1"];

/// R11：只能经 `clairmap_platform::source` 访问文件系统、不得启动子进程的业务模块目录（ADR-0032）。
/// `parse`（解析的消费循环，ADR-0034）只经对象存储取数、经 `infra/sandbox` 启动 worker，同样不碰文件系统与子进程；
/// `extract`（抽取，ADR-0039 D93 第 3 点）是核心里的 CPU 计算，只读库里的 IR 文本，同样不碰文件系统；
/// `modules/<名>.rs` 与 `modules/<名>/` 目录都归它（[`classify`] 两种写法都认）。
const SOURCE_ONLY_MODULES: &[&str] = &["ingest", "note", "parse", "extract"];

/// R13：核心 crate 的位置（相对工作区根，`/` 分隔）。它的非测试代码不得出现 `std::process::Command`。
const CORE_CRATE: &str = "crates/clairmap-core/";

/// R14：唯一可以调用 `clairmap_platform::sandbox::launch`（与 `launch_unconfined`）的位置：核心的 `infra/sandbox`
/// （目录形式 `infra/sandbox/`，以及它改成目录之前的 `infra/sandbox.rs`）。
const SANDBOX_LAUNCH_DIR: &str = "crates/clairmap-core/src/infra/sandbox/";
const SANDBOX_LAUNCH_FILE: &str = "crates/clairmap-core/src/infra/sandbox.rs";

/// R14：唯一可以调用 `clairmap_platform::sandbox::confine` 的函数的 crate。
const WORKER_CRATE: &str = "crates/clairmap-worker/";

/// worker 的源码目录（R12 的 worker 一侧按它判断是否要求编码文件在场）。
const WORKER_SRC: &str = "crates/clairmap-worker/src/";

/// R14：定义这些函数的平台 crate 自己不受检。
const PLATFORM_CRATE: &str = "crates/clairmap-platform/";

/// R11：整个核心里唯一可以调用 `parse_zone_identifier` 的文件（相对工作区根，`/` 分隔；D31），且只有一处调用。
const ZONE_PARSE_FILE: &str = "crates/clairmap-core/src/modules/ingest/file.rs";

/// R12：`encoding_rs` 唯一允许出现的文件（相对工作区根，`/` 分隔）。
const ENCODING_FILE: &str = "crates/clairmap-core/src/text.rs";
/// R12：worker 一侧唯一允许出现 `encoding_rs` 的文件（文本类文档的编码识别与流式解码，ADR-0035 D52 第 2 点、D57 第 1 点）。
const WORKER_ENCODING_FILE: &str = "crates/clairmap-worker/src/kinds/text/encoding.rs";

/// R12：源文件访问层，不得引用网络类型（相对工作区根，`/` 分隔）；若它改成目录（`source/`），目录下的文件同样受检。
const SOURCE_ACCESS_FILE: &str = "crates/clairmap-platform/src/source.rs";
const SOURCE_ACCESS_DIR: &str = "crates/clairmap-platform/src/source/";

/// R15：受检的 crate（核心与适配层）；其中只有语义分析模块可以引用网络类型。
const NETWORK_FREE_CRATES: &[&str] = &["crates/clairmap-core/", "crates/clairmap-cli/"];
const LLM_MODULE_DIR: &str = "crates/clairmap-core/src/modules/llm/";
const LLM_MODULE_FILE: &str = "crates/clairmap-core/src/modules/llm.rs";

/// R15 额外认的 TLS 与证书类 crate（R12 的 [`NETWORK_CRATES`] 之外）。
const TLS_CRATES: &str = "ring|webpki|webpki_roots|rustls_pki_types|rustls_native_certs|aws_lc_rs";

static TLS_CRATE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"\b(?:{TLS_CRATES})\s*::|\b(?:use|extern\s+crate)\s+(?:::)?(?:{TLS_CRATES})\b"
    ))
    .expect("正则有效")
});

/// 平台 crate 的源码目录：它在场时才要求 [`SOURCE_ACCESS_FILE`] 存在（最小工作区的单元测试里没有平台 crate）。
const PLATFORM_SRC: &str = "crates/clairmap-platform/src/";

/// 业务模块：目录名与表名前缀（模块键）。`report` 目前没有表，前缀未登记。
struct Module {
    dir: &'static str,
    key: Option<&'static str>,
}

const MODULES: &[Module] = &[
    Module {
        dir: "audit",
        key: Some("aud"),
    },
    Module {
        dir: "project",
        key: Some("prj"),
    },
    Module {
        dir: "ingest",
        key: Some("ing"),
    },
    Module {
        dir: "parse",
        key: Some("prs"),
    },
    Module {
        dir: "extract",
        key: Some("ext"),
    },
    Module {
        dir: "resolve",
        key: Some("ers"),
    },
    Module {
        dir: "graph",
        key: Some("grf"),
    },
    Module {
        dir: "note",
        key: Some("nte"),
    },
    Module {
        dir: "search",
        key: Some("sch"),
    },
    Module {
        dir: "llm",
        key: Some("llm"),
    },
    Module {
        dir: "report",
        key: None,
    },
    Module {
        dir: "qa",
        key: Some("qa"),
    },
    Module {
        dir: "navigation",
        key: Some("nav"),
    },
    Module {
        dir: "classify",
        key: Some("cls"),
    },
    Module {
        dir: "rsk",
        key: Some("rsk"),
    },
];

/// infra 的表前缀：`sys_`（基础设施表）与 `job_`（任务表）。不再细分到 `infra/db` 与 `infra/jobs`，
/// 因为两类表的迁移文件都放在 `infra/db/migrations` 里（ADR-0027 第 9 条的迁移执行器在 `infra/db`）。
const INFRA_PREFIXES: &[&str] = &["sys", "job"];

/// 允许使用整数主键（rowid 别名）的 (表, 列)（ADR-0027 第 5 条）。
const INT_PK_WHITELIST: &[(&str, &str)] = &[("aud_event", "seq"), ("sch_block_map", "rid")];

/// 与 `Auditor` 连用即视为“空实现”的词（R7）。
const NOOP_WORDS: &[&str] = &[
    "noop",
    "nop",
    "null",
    "disabled",
    "disable",
    "skip",
    "skipped",
    "bypass",
    "dummy",
    "void",
    "silent",
    "discard",
    "discarding",
    "fake",
    "mock",
    "stub",
    "ignore",
    "ignored",
    "off",
    "none",
    "no",
];

/// 一条违规。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Violation {
    /// 文件，相对工作区根，`/` 分隔。
    pub path: String,
    /// 行号（从 1 起）。
    pub line: usize,
    /// 规则号，如 `R1`。
    pub rule: &'static str,
    /// 中文说明。
    pub message: String,
}

impl Violation {
    /// 输出给人看的一行。
    pub(crate) fn render(&self) -> String {
        format!(
            "{}:{} [{}] {}",
            self.path, self.line, self.rule, self.message
        )
    }
}

/// 一个待检查的源文件。
pub(crate) struct SourceFile {
    /// 相对工作区根，`/` 分隔。
    pub path: String,
    pub text: String,
}

/// 文件在工作区里的位置，决定适用哪些规则。
#[derive(Debug, PartialEq, Eq)]
enum Place {
    /// `crates/clairmap-core/src/modules/<目录>` 下的文件（含它的 `store`）。
    Module {
        dir: &'static str,
        key: Option<&'static str>,
    },
    /// `modules/` 下没有登记的目录。
    UnknownModule(String),
    /// `modules/mod.rs`。
    ModulesRoot,
    /// `infra/` 下的文件；`db` 为真表示在 `infra/db` 里。
    Infra { db: bool },
    /// 核心引擎的其余文件（lib.rs、commands、doctor 等）。
    CoreOther,
    /// 其他 crate，或核心引擎的 `src` 之外（tests 等）。
    Elsewhere,
}

fn classify(path: &str) -> Place {
    let Some(rest) = path.strip_prefix(CORE_SRC) else {
        return Place::Elsewhere;
    };
    if let Some(rest) = rest.strip_prefix("modules/") {
        let (first, tail) = match rest.split_once('/') {
            Some((first, tail)) => (first, Some(tail)),
            None => (rest, None),
        };
        // `modules/<名>.rs` 与 `modules/<名>/…` 都属于模块 <名>
        let name = if tail.is_none() {
            first.strip_suffix(".rs").unwrap_or(first)
        } else {
            first
        };
        if tail.is_none() && name == "mod" {
            return Place::ModulesRoot;
        }
        return match MODULES.iter().find(|module| module.dir == name) {
            Some(module) => Place::Module {
                dir: module.dir,
                key: module.key,
            },
            None => Place::UnknownModule(name.to_string()),
        };
    }
    if rest.starts_with("infra/") {
        return Place::Infra {
            db: rest == "infra/db.rs" || rest.starts_with("infra/db/"),
        };
    }
    Place::CoreOther
}

/// 本位置可以引用或创建的表前缀。
fn owned_prefixes(place: &Place) -> Vec<&'static str> {
    match place {
        Place::Module { key: Some(key), .. } => vec![*key],
        Place::Infra { .. } => INFRA_PREFIXES.to_vec(),
        _ => Vec::new(),
    }
}

fn all_prefixes() -> Vec<&'static str> {
    MODULES
        .iter()
        .filter_map(|module| module.key)
        .chain(INFRA_PREFIXES.iter().copied())
        .collect()
}

/// 前缀对应的模块目录名（infra 前缀返回 `infra`）。
fn owner_of_prefix(prefix: &str) -> &'static str {
    MODULES
        .iter()
        .find(|module| module.key == Some(prefix))
        .map_or("infra", |module| module.dir)
}

/// 一段待扫描的 SQL：`.sql` 文件整体，或 Rust 里的一个字符串字面量。
struct SqlUnit {
    /// 已抹掉注释与单引号字符串内容的 SQL。
    text: String,
    /// 起始行。
    line: usize,
    /// `text` 里的换行与源码行号的对应关系（见 `scan::Literal::breaks`）；
    /// `None` 表示 `text` 与源码逐行一致（`.sql` 文件）。Rust 字面量里的 `\n` 转义不是源码换行，不能直接数。
    breaks: Option<Vec<(usize, usize)>>,
    /// 看起来是 SQL：`.sql` 文件、传给 `execute` 一类方法的字面量，或含 SQL 关键字的字面量。
    sqlish: bool,
    /// 确定是 SQL：`.sql` 文件，或字面量直接作为 `execute`、`prepare` 等方法的参数。
    executed: bool,
    /// 字面量在骨架里的字节偏移（`.sql` 文件为 0），用来判断它是否在测试代码里。
    offset: usize,
}

impl SqlUnit {
    /// `text` 里某个字节偏移对应的源码行号。
    fn line_of(&self, offset: usize) -> usize {
        let offset = offset.min(self.text.len());
        match &self.breaks {
            None => self.line + line_at(&self.text, offset) - 1,
            Some(breaks) => source_line_at(self.line, breaks, self.text[..offset].chars().count()),
        }
    }
}

/// Rust 字符串字面量原文（R8 要扫 serde 名；整串表名检查也用它）。
struct RawLiteral {
    text: String,
    /// 在骨架里的字节偏移。
    offset: usize,
    line: usize,
    breaks: Vec<(usize, usize)>,
}

impl RawLiteral {
    /// `text` 里某个字节偏移对应的源码行号。
    fn line_of(&self, offset: usize) -> usize {
        let offset = offset.min(self.text.len());
        source_line_at(self.line, &self.breaks, self.text[..offset].chars().count())
    }
}

/// 一个文件扫描后的结果。
struct Analysis {
    /// Rust 骨架（注释、字符串内容已抹掉）；`.sql` 文件为空。
    skeleton: String,
    units: Vec<SqlUnit>,
    is_rust: bool,
    literals: Vec<RawLiteral>,
    /// 骨架里 `#[cfg(test)] mod x { … }` 的字节范围。
    test_regions: Vec<(usize, usize)>,
    /// 这个文件里 `#[cfg(test)] mod x;` 声明的外部测试模块名。
    test_mod_declarations: Vec<String>,
    /// 文件整体是测试代码：`tests.rs`、`*_tests.rs`、`tests/` 下的文件，或被 `#[cfg(test)] mod x;` 声明的文件。
    test_file: bool,
    /// 有效的 `xtask-allow` 标记：（标记所在行，规则号）。写了理由、且规则允许豁免。
    allows: Vec<(usize, String)>,
    /// 不合规的 `xtask-allow` 标记：（行号，说明）。
    bad_allows: Vec<(usize, String)>,
}

impl Analysis {
    /// 骨架里的某个位置是否在测试代码里。
    fn in_test(&self, offset: usize) -> bool {
        self.test_file
            || self
                .test_regions
                .iter()
                .any(|(start, end)| (*start..*end).contains(&offset))
    }

    /// 在 `lines` 中任一行、或其上一行，有没有豁免 `rule` 的标记。
    fn allowed(&self, rule: &str, lines: &[usize]) -> bool {
        self.allows.iter().any(|(marker, allowed)| {
            allowed == rule
                && lines
                    .iter()
                    .any(|line| marker == line || marker + 1 == *line)
        })
    }
}

/// 注释里的豁免标记：`// xtask-allow(R1): 理由`、`-- xtask-allow(R1): 理由`、`/* xtask-allow(R1): 理由 */`。
static ALLOW_MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?://|--|/\*)\s*xtask-allow\(\s*([A-Za-z0-9_]+)\s*\)(?:\s*:\s*(\S[^\r\n]*))?")
        .expect("正则有效")
});

/// （行号，规则号或说明）的列表。
type Marks = Vec<(usize, String)>;

/// 读出文件里的全部 `xtask-allow` 标记，返回（有效的，不合规的）。
fn collect_allows(text: &str) -> (Marks, Marks) {
    let mut allows = Vec::new();
    let mut bad = Vec::new();
    for (index, line) in text.lines().enumerate() {
        for captures in ALLOW_MARKER.captures_iter(line) {
            let rule = captures[1].to_ascii_uppercase();
            let has_reason = captures
                .get(2)
                .is_some_and(|reason| reason.as_str().chars().any(char::is_alphanumeric));
            if !ALLOWABLE_RULES.contains(&rule.as_str()) {
                bad.push((
                    index + 1,
                    format!(
                        "xtask-allow({rule}) 无效：只有 {} 可以豁免，其余规则是安全与存储红线，没有逃生口",
                        ALLOWABLE_RULES.join("、")
                    ),
                ));
            } else if !has_reason {
                bad.push((
                    index + 1,
                    format!("xtask-allow({rule}) 缺少理由：写成 `xtask-allow({rule}): <理由>`"),
                ));
            } else {
                allows.push((index + 1, rule));
            }
        }
    }
    (allows, bad)
}

static SQL_KEYWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:SELECT|INSERT|UPDATE|DELETE|CREATE|DROP|ALTER|PRAGMA|VACUUM|ATTACH|DETACH|REINDEX|REPLACE\s+INTO)\b|(?-i:\b(?:ANALYZE|EXPLAIN)\b)",
    )
    .expect("正则有效")
});

/// 字面量紧跟在 `execute(`、`query_all(` 这类调用的左括号后。包含 rusqlite 的名字（防止回流）与
/// 业务代码真正用的 `Tx` / `Query` 方法（`query_opt`、`query_all`、`query_i64`、`query_text`、`for_each`）。
static EXEC_CONTEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\.\s*(?:execute|execute_batch|prepare|prepare_cached|query_row|query_map|query|query_opt|query_all|query_i64|query_text|for_each)\s*\(\s*(?:&\s*)?(?:format!\s*\(\s*)?$",
    )
    .expect("正则有效")
});

/// 按文件名判断是测试代码：`tests.rs`、`*_tests.rs` 或位于 `tests/` 目录下。
fn is_test_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name == "tests.rs" || name.ends_with("_tests.rs") || path.contains("/tests/")
}

static CFG_TEST_MOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{")
        .expect("正则有效")
});

static CFG_TEST_MOD_DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;")
        .expect("正则有效")
});

/// `#[cfg(test)] mod x;` 声明的外部文件：`<目录>/x.rs`、`<目录>/x/` 下的全部文件。
/// 目录是声明所在文件的模块目录：`mod.rs`、`lib.rs`、`main.rs` 取所在目录，其他文件取同名目录。
fn declared_test_paths(path: &str, names: &[String]) -> Vec<(String, bool)> {
    let (parent, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = file.strip_suffix(".rs").unwrap_or(file);
    let dir = if matches!(stem, "mod" | "lib" | "main") {
        parent.to_string()
    } else if parent.is_empty() {
        stem.to_string()
    } else {
        format!("{parent}/{stem}")
    };
    let join = |name: &str| {
        if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        }
    };
    names
        .iter()
        .flat_map(|name| {
            [
                (format!("{}.rs", join(name)), false),
                (format!("{}/", join(name)), true),
            ]
        })
        .collect()
}

/// 骨架里 `#[cfg(test)] mod x { … }` 的字节范围（骨架里字符串与注释已抹掉，花括号可以直接配对）。
fn test_regions(skeleton: &str) -> Vec<(usize, usize)> {
    let bytes = skeleton.as_bytes();
    CFG_TEST_MOD
        .find_iter(skeleton)
        .map(|found| {
            let mut depth = 0usize;
            let mut end = bytes.len();
            for (offset, byte) in bytes.iter().enumerate().skip(found.end() - 1) {
                match byte {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = offset + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            (found.start(), end)
        })
        .collect()
}

fn analyze(file: &SourceFile) -> Option<Analysis> {
    let extension = Path::new(&file.path).extension()?.to_str()?;
    let (allows, bad_allows) = collect_allows(&file.text);
    match extension {
        "sql" => Some(Analysis {
            skeleton: String::new(),
            units: vec![SqlUnit {
                text: clean_sql(&file.text),
                line: 1,
                breaks: None,
                sqlish: true,
                executed: true,
                offset: 0,
            }],
            is_rust: false,
            literals: Vec::new(),
            test_regions: Vec::new(),
            test_mod_declarations: Vec::new(),
            test_file: false,
            allows,
            bad_allows,
        }),
        "rs" => {
            let scanned = scan_rust(&file.text);
            let mut units = Vec::new();
            let mut literals = Vec::new();
            for literal in scanned.literals {
                let prefix = &scanned.skeleton[..literal.offset];
                let mut from = prefix.len().saturating_sub(80);
                while !prefix.is_char_boundary(from) {
                    from += 1;
                }
                let executed = EXEC_CONTEXT.is_match(&prefix[from..]);
                let text = clean_sql(&literal.text);
                let sqlish = executed || SQL_KEYWORD.is_match(&text);
                units.push(SqlUnit {
                    text,
                    line: literal.line,
                    breaks: Some(literal.breaks.clone()),
                    sqlish,
                    executed,
                    offset: literal.offset,
                });
                literals.push(RawLiteral {
                    text: literal.text,
                    offset: literal.offset,
                    line: literal.line,
                    breaks: literal.breaks,
                });
            }
            Some(Analysis {
                test_regions: test_regions(&scanned.skeleton),
                test_mod_declarations: CFG_TEST_MOD_DECLARATION
                    .captures_iter(&scanned.skeleton)
                    .map(|captures| captures[1].to_string())
                    .collect(),
                test_file: is_test_file(&file.path),
                skeleton: scanned.skeleton,
                units,
                is_rust: true,
                literals,
                allows,
                bad_allows,
            })
        }
        _ => None,
    }
}

/// 表引用：前缀标识符。前面不能是 `.`（别名的列）、`:` `@` `$`（命名参数）、`{`（格式化占位符）；
/// `main.`、`temp.` 限定的表名照常算。
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    let prefixes = all_prefixes().join("|");
    Regex::new(&format!(
        r"(?i)(?:^|[^A-Za-z0-9_.:@${{])(?:(?:main|temp)\s*\.\s*)?((?:{prefixes})_[a-z][a-z0-9_]*)"
    ))
    .expect("正则有效")
});

/// DDL 里的对象名：裸标识符，或加了引号的名称（双引号、反引号、方括号、单引号，名称里可以有空格）。
const OBJECT_NAME: &str = r#"(?:"[^"]+"|`[^`]+`|\[[^\]]+\]|'[^']+'|[A-Za-z_][A-Za-z0-9_]*)"#;

/// `CREATE TABLE|INDEX|TRIGGER|VIEW 名称`，名称之后必须跟着 DDL 才有的词，免得把英文句子当成 DDL。
/// 触发器可以省略 BEFORE / AFTER 直接写 `DELETE ON …`，所以名称之后也接受 DELETE、INSERT、UPDATE
/// （只对触发器有效，由调用方过滤）。分组：1 种类，2 名称，3 名称之后的词。
static DDL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)\bCREATE\s+(?:UNIQUE\s+)?(?:VIRTUAL\s+)?(?:TEMP(?:ORARY)?\s+)?(TABLE|INDEX|TRIGGER|VIEW)\s+(?:IF\s+NOT\s+EXISTS\s+)?(?:(?:main|temp)\s*\.\s*)?({OBJECT_NAME})\s*(\(|\bAS\b|\bON\b|\bUSING\b|\bBEFORE\b|\bAFTER\b|\bINSTEAD\b|\bDELETE\b|\bINSERT\b|\bUPDATE\b)"
    ))
    .expect("正则有效")
});

/// `ALTER TABLE 旧名 RENAME TO 新名`：新名也要带本模块前缀。分组 1 是新名。
static ALTER_RENAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)\bALTER\s+TABLE\s+(?:(?:main|temp)\s*\.\s*)?{OBJECT_NAME}\s+RENAME\s+TO\s+({OBJECT_NAME})"
    ))
    .expect("正则有效")
});

/// 去掉对象名两侧的引号，返回（名称本身，名称在 token 内的起始偏移）。
fn unquote(token: &str) -> (&str, usize) {
    match token.chars().next() {
        Some('"' | '`' | '[' | '\'') if token.len() >= 2 => (&token[1..token.len() - 1], 1),
        _ => (token, 0),
    }
}

/// infra/db 的测试代码免检 R1、R2、R5：数据库层的测试要把任意 SQL（含别的模块的触发器名、
/// 随手建的临时表）交给 SQL 守卫，这些只是测试输入，不是真实的表引用或表定义。
/// 业务模块的测试代码照常检查。
fn exempt_fixture(place: &Place, analysis: &Analysis, unit: &SqlUnit) -> bool {
    matches!(place, Place::Infra { db: true }) && analysis.in_test(unit.offset)
}

/// 本位置建表时的规则说明。
fn ddl_hint(place: &Place) -> String {
    match place {
        Place::Module {
            dir,
            key: Some(key),
            ..
        } => format!(
            "模块 {dir} 的表、索引、触发器与视图名称必须以 `{key}_` 开头（ADR-0027 第 8 条）"
        ),
        Place::Module { dir, key: None, .. } => format!(
            "模块 {dir} 目前没有表前缀；要建表，先在 ADR-0027 登记前缀并加入 xtask 的模块表"
        ),
        Place::Infra { .. } => {
            "infra 的表、索引、触发器与视图名称必须以 `sys_` 或 `job_` 开头（ADR-0027 第 8 条）"
                .to_string()
        }
        _ => "建表只能写在业务模块（modules/<模块>）或 infra/db 中（ADR-0027 第 8 条）".to_string(),
    }
}

/// 全部 `CREATE TABLE` 的表名（小写，去引号），取自所有 `.sql` 文件与 Rust 里的 DDL 字面量。
fn registered_tables(analyzed: &[(&SourceFile, Place, Analysis)]) -> HashSet<String> {
    let mut tables = HashSet::new();
    for (_, _, analysis) in analyzed {
        for unit in analysis.units.iter().filter(|unit| unit.sqlish) {
            for captures in DDL.captures_iter(&unit.text) {
                if captures[1].eq_ignore_ascii_case("TABLE") {
                    tables.insert(unquote(&captures[2]).0.to_ascii_lowercase());
                }
            }
        }
    }
    tables
}

/// 违规提示里的逃生口说明。
const ALLOW_HINT: &str = "确实无法避免时，在同一行或上一行写 `xtask-allow(R1): <理由>`（理由必填）";

/// R1 与 R2：表引用与 DDL 名称。
fn check_tables(
    path: &str,
    place: &Place,
    analysis: &Analysis,
    registered: &HashSet<String>,
    out: &mut Vec<Violation>,
) {
    let owned = owned_prefixes(place);
    for (index, unit) in analysis.units.iter().enumerate() {
        // 业务模块里整串恰为别的模块已登记表名的字面量：把表名存成常量再拼 SQL 也是跨模块访问
        if let (Place::Module { .. }, false, Some(literal)) =
            (place, unit.sqlish, analysis.literals.get(index))
        {
            let lowered = literal.text.trim().to_ascii_lowercase();
            let prefix = lowered.split('_').next().unwrap_or_default();
            if registered.contains(&lowered)
                && all_prefixes().contains(&prefix)
                && !owned.contains(&prefix)
                && !analysis.allowed("R1", &[literal.line])
            {
                out.push(Violation {
                    path: path.to_string(),
                    line: literal.line,
                    rule: "R1",
                    message: format!(
                        "字符串 `{lowered}` 是 {} 模块的表名：把表名存成常量再拼进 SQL 同样算跨模块访问，\
                         跨模块只能调用对方的公开接口或订阅事件（ARC-005）；{ALLOW_HINT}",
                        owner_of_prefix(prefix)
                    ),
                });
            }
        }
        if !unit.sqlish || exempt_fixture(place, analysis, unit) {
            continue;
        }
        let mut reported_names = HashSet::new();
        // 同一段 SQL 里同一张表只报一次
        let mut referenced = HashSet::new();
        // R2：CREATE 的名称与 ALTER TABLE … RENAME TO 的新名
        let mut names: Vec<(usize, usize)> = Vec::new();
        for captures in DDL.captures_iter(&unit.text) {
            let tail = captures[3].to_ascii_uppercase();
            if !captures[1].eq_ignore_ascii_case("TRIGGER")
                && matches!(tail.as_str(), "DELETE" | "INSERT" | "UPDATE")
            {
                continue;
            }
            let name = captures.get(2).expect("名称分组存在");
            names.push((name.start(), name.end()));
        }
        for captures in ALTER_RENAME.captures_iter(&unit.text) {
            let name = captures.get(1).expect("名称分组存在");
            names.push((name.start(), name.end()));
        }
        for (start, end) in names {
            let (inner, skip) = unquote(&unit.text[start..end]);
            let lowered = inner.to_ascii_lowercase();
            if owned
                .iter()
                .any(|prefix| lowered.starts_with(&format!("{prefix}_")))
            {
                continue;
            }
            reported_names.insert(start + skip);
            out.push(Violation {
                path: path.to_string(),
                line: unit.line_of(start + skip),
                rule: "R2",
                message: format!("DDL 名称 `{inner}` 不合规：{}（ARC-005）", ddl_hint(place)),
            });
        }
        // R1
        for captures in REFERENCE.captures_iter(&unit.text) {
            let name = captures.get(1).expect("名称分组存在");
            if reported_names.contains(&name.start()) {
                continue;
            }
            let lowered = name.as_str().to_ascii_lowercase();
            let prefix = lowered.split('_').next().unwrap_or_default();
            if owned.contains(&prefix) || !referenced.insert(lowered.clone()) {
                continue;
            }
            let line = unit.line_of(name.start());
            if analysis.allowed("R1", &[line, unit.line]) {
                continue;
            }
            let owner = owner_of_prefix(prefix);
            let message = if owner == "infra" {
                format!(
                    "疑似引用 infra 的表 `{}`（标识符以 infra 的表前缀 `{prefix}_` 开头）：`sys_`、`job_` 表只有 infra 自己可以引用，\
                     业务模块经 infra 的公开接口使用（ARC-005）；若它其实是列名、别名或普通文本，请改名；{ALLOW_HINT}",
                    name.as_str()
                )
            } else if matches!(place, Place::Infra { .. }) {
                format!(
                    "infra 疑似引用 {owner} 模块的表 `{}`：infra 不得依赖业务模块的表（ARC-005）；\
                     若它其实是列名、别名或普通文本，请改名；{ALLOW_HINT}",
                    name.as_str()
                )
            } else {
                format!(
                    "疑似引用 {owner} 模块的表 `{}`（标识符以 {owner} 的表前缀 `{prefix}_` 开头）：跨模块只能调用对方的公开接口或订阅事件（ARC-005）；\
                     若它其实是列名、别名或普通文本，请不要用其他模块的前缀命名；{ALLOW_HINT}",
                    name.as_str()
                )
            };
            out.push(Violation {
                path: path.to_string(),
                line,
                rule: "R1",
                message,
            });
        }
    }
}

static AUTOINCREMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bAUTOINCREMENT\b").expect("正则有效"));

static PRIMARY_KEY_WORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bPRIMARY\s+KEY\b").expect("正则有效"));

/// 表级主键约束：`PRIMARY KEY (a)`、`CONSTRAINT pk PRIMARY KEY (a DESC)`。分组 1 是括号里的列表。
static TABLE_PRIMARY_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bPRIMARY\s+KEY\s*\(([^)]*)\)").expect("正则有效"));

/// `CREATE TABLE 名称` 之后的列定义括号里的内容，返回它在 `text` 里的字节范围（不含括号）。
/// 名称之后不是 `(`（`AS SELECT …`、`USING fts5(…)`）时返回 `None`；括号没闭合时取到文本末尾。
fn table_body(text: &str, name_end: usize) -> Option<(usize, usize)> {
    let rest = &text[name_end..];
    let open = name_end + (rest.len() - rest.trim_start().len());
    if !text[open..].starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (at, c) in text[open..].char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '`') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return Some((open + 1, open + at));
                }
            }
            _ => {}
        }
    }
    Some((open + 1, text.len()))
}

/// 按顶层逗号切开列定义；括号与引号里的逗号不算。返回（片段在 `text` 里的起始偏移，片段）。
fn split_top_level(text: &str, base: usize) -> Vec<(usize, &str)> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    let mut quote: Option<char> = None;
    for (at, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '`') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => {
                parts.push((base + start, &text[start..at]));
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push((base + start, &text[start..]));
    parts
}

/// 片段开头的名字（可加引号）：（去引号的名字，是否加了引号，名字起始偏移，名字之后的文本）。
fn leading_name(segment: &str) -> Option<(String, bool, usize, &str)> {
    let trimmed = segment.trim_start();
    let lead = segment.len() - trimmed.len();
    let first = trimmed.chars().next()?;
    if matches!(first, '"' | '`' | '[' | '\'') {
        let close = if first == '[' { ']' } else { first };
        let end = trimmed[1..].find(close)? + 1;
        Some((trimmed[1..end].to_string(), true, lead, &trimmed[end + 1..]))
    } else {
        let end = trimmed
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(trimmed.len());
        if end == 0 {
            return None;
        }
        Some((trimmed[..end].to_string(), false, lead, &trimmed[end..]))
    }
}

/// 一张表里的整数主键列：（列名在 `text` 里的偏移，列名小写）。
///
/// 列级：`列 INTEGER … PRIMARY KEY`（中间可以有 NOT NULL、DEFAULT、CONSTRAINT 名等任何东西，列名可以加引号）；
/// 表级：`PRIMARY KEY (列)` 且该列声明为 INTEGER。两者都是 SQLite 的 rowid 别名。
fn integer_primary_keys(text: &str, body: (usize, usize)) -> Vec<(usize, String)> {
    let segments = split_top_level(&text[body.0..body.1], body.0);
    // 列名（小写）-> 类型是不是 INTEGER
    let mut integer_columns: Vec<String> = Vec::new();
    let mut found = Vec::new();
    for (base, segment) in &segments {
        let Some((name, quoted, lead, rest)) = leading_name(segment) else {
            continue;
        };
        let is_constraint = !quoted
            && matches!(
                name.to_ascii_uppercase().as_str(),
                "CONSTRAINT" | "PRIMARY" | "UNIQUE" | "CHECK" | "FOREIGN"
            );
        if is_constraint {
            continue;
        }
        let declared_integer = leading_name(rest)
            .is_some_and(|(kind, quoted, _, _)| !quoted && kind.eq_ignore_ascii_case("INTEGER"));
        if declared_integer {
            integer_columns.push(name.to_ascii_lowercase());
            if PRIMARY_KEY_WORDS.is_match(rest) {
                found.push((base + lead + usize::from(quoted), name.to_ascii_lowercase()));
            }
        }
    }
    for (base, segment) in &segments {
        let Some((name, quoted, _, _)) = leading_name(segment) else {
            continue;
        };
        let is_constraint = !quoted
            && matches!(
                name.to_ascii_uppercase().as_str(),
                "CONSTRAINT" | "PRIMARY" | "UNIQUE" | "CHECK" | "FOREIGN"
            );
        if !is_constraint {
            continue;
        }
        let Some(captures) = TABLE_PRIMARY_KEY.captures(segment) else {
            continue;
        };
        let list = captures.get(1).expect("列表分组存在");
        let columns: Vec<&str> = list.as_str().split(',').collect();
        if columns.len() != 1 {
            continue;
        }
        let Some((column, _, lead, _)) = leading_name(columns[0]) else {
            continue;
        };
        let column = column.to_ascii_lowercase();
        if integer_columns.contains(&column) {
            found.push((base + list.start() + lead, column));
        }
    }
    found
}

/// R5：AUTOINCREMENT 与整数主键。
fn check_primary_keys(path: &str, place: &Place, analysis: &Analysis, out: &mut Vec<Violation>) {
    for unit in analysis
        .units
        .iter()
        .filter(|unit| unit.sqlish && !exempt_fixture(place, analysis, unit))
    {
        for found in AUTOINCREMENT.find_iter(&unit.text) {
            out.push(Violation {
                path: path.to_string(),
                line: unit.line_of(found.start()),
                rule: "R5",
                message: "禁止 AUTOINCREMENT：不用自增整数做跨表引用，记录 ID 用 UUIDv7 或确定性 ID（ARC-009、ADR-0027 第 5 条）"
                    .to_string(),
            });
        }
        for captures in DDL
            .captures_iter(&unit.text)
            .filter(|captures| captures[1].eq_ignore_ascii_case("TABLE"))
        {
            let name = captures.get(2).expect("名称分组存在");
            let table = unquote(name.as_str()).0.to_ascii_lowercase();
            let Some(body) = table_body(&unit.text, name.end()) else {
                continue;
            };
            for (offset, column) in integer_primary_keys(&unit.text, body) {
                if INT_PK_WHITELIST.contains(&(table.as_str(), column.as_str())) {
                    continue;
                }
                out.push(Violation {
                    path: path.to_string(),
                    line: unit.line_of(offset),
                    rule: "R5",
                    message: format!(
                        "整数主键 `{table}.{column}` 不在白名单：整数主键只允许 aud_event.seq 与 sch_block_map.rid，\
                         其余表用 TEXT 主键存 UUIDv7 或确定性 ID（ARC-009、ADR-0027 第 5 条）"
                    ),
                });
            }
        }
    }
}

/// 一条完整的事务控制语句（整条语句，大小写不论）。`BEGIN {mode}` 是格式化占位符。
/// 裸 `END` 是 COMMIT 的同义词；触发器自己的 `END` 由 [`top_level_statements`] 先剔除。
static TRANSACTION_STATEMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?is)^(?:BEGIN(?:\s+(?:DEFERRED|IMMEDIATE|EXCLUSIVE|\{[^}]*\}))?(?:\s+TRANSACTION)?|COMMIT(?:\s+TRANSACTION)?|END(?:\s+TRANSACTION)?|ROLLBACK(?:\s+TRANSACTION)?(?:\s+TO(?:\s+SAVEPOINT)?\s+\S+)?|SAVEPOINT\s+\S+|RELEASE(?:\s+SAVEPOINT)?\s+\S+)$",
    )
    .expect("正则有效")
});

/// rusqlite 的事务与保存点 API：方法调用（`.transaction(`、`.savepoint(`…）与构造函数（`Transaction::new(`…）。
static TRANSACTION_CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\.\s*(?:transaction|unchecked_transaction|transaction_with_behavior|savepoint|savepoint_with_name)\s*(?:::\s*<[^>]*>\s*)?\(|\b(?:Transaction|Savepoint)\s*::\s*(?:new|new_unchecked|with_name)\s*\(",
    )
    .expect("正则有效")
});

static TRIGGER_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)^CREATE\s+(?:TEMP(?:ORARY)?\s+)?TRIGGER\b").expect("正则有效")
});

static BEGIN_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bBEGIN\b").expect("正则有效"));

/// 按分号切开 SQL，返回每条语句（去掉首尾空白）及其起始偏移。
fn statements(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for piece in text.split(';') {
        let trimmed = piece.trim();
        if !trimmed.is_empty() {
            let lead = piece.len() - piece.trim_start().len();
            out.push((start + lead, trimmed));
        }
        start += piece.len() + 1;
    }
    out
}

/// 顶层语句：触发器 `CREATE TRIGGER … BEGIN …; …; END` 在按分号切开后会剩下一条裸 `END`，
/// 它连同触发器体里的语句都不是事务控制，这里剔除，只保留 CREATE TRIGGER 那一条。
fn top_level_statements(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut in_trigger = false;
    for (offset, statement) in statements(text) {
        if in_trigger {
            if statement.eq_ignore_ascii_case("END") {
                in_trigger = false;
            }
            continue;
        }
        if TRIGGER_HEADER.is_match(statement) && BEGIN_WORD.is_match(statement) {
            in_trigger = true;
        }
        out.push((offset, statement));
    }
    out
}

/// R6：事务控制只在 `infra/db`。
///
/// 触发器里的 `BEGIN … END` 不算；`RAISE(ROLLBACK, …)` 同理。Rust 里的字面量要么直接传给
/// `execute` 一类方法，要么首词是大写（`"BEGIN IMMEDIATE"`），否则按普通字符串处理，免得把
/// `phase: "begin"` 这样的枚举名当成事务语句。裸 `END` 另外要求字面量是执行位置的参数或包含多条语句，
/// 免得把一个叫 `"END"` 的标记字符串当成提交。
fn check_transactions(path: &str, place: &Place, analysis: &Analysis, out: &mut Vec<Violation>) {
    if matches!(place, Place::Infra { db: true }) {
        return;
    }
    for unit in &analysis.units {
        let statement_count = statements(&unit.text).len();
        for (offset, statement) in top_level_statements(&unit.text) {
            if !TRANSACTION_STATEMENT.is_match(statement) {
                continue;
            }
            if statement.eq_ignore_ascii_case("END") && !(unit.executed || statement_count > 1) {
                continue;
            }
            let first_word = statement.split_whitespace().next().unwrap_or_default();
            let upper = first_word.chars().all(|c| c.is_ascii_uppercase());
            if !(unit.executed || upper) {
                continue;
            }
            out.push(Violation {
                path: path.to_string(),
                line: unit.line_of(offset),
                rule: "R6",
                message: format!(
                    "事务控制语句 `{}` 只允许出现在 infra/db：业务写入经 `Db::write` 或 `Db::begin_op`，事务边界与审计在那里统一处理（LOG-003、ADR-0028）",
                    statement.split_whitespace().collect::<Vec<_>>().join(" ")
                ),
            });
        }
    }
    if analysis.is_rust {
        for found in TRANSACTION_CALL.find_iter(&analysis.skeleton) {
            out.push(Violation {
                path: path.to_string(),
                line: line_at(&analysis.skeleton, found.start()),
                rule: "R6",
                message: "事务控制调用（.transaction(、.savepoint(、Transaction::new( 等）只允许出现在 infra/db：业务写入经 `Db::write` 或 `Db::begin_op`（LOG-003、ADR-0028）".to_string(),
            });
        }
    }
}

static RUSQLITE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\brusqlite\b").expect("正则有效"));

/// R3：rusqlite 只在 `infra/db`（ADR-0028 第 8 条、storage.md）。业务模块的 `store` 也不例外：
/// 业务写入只经 `Tx`（`Tx::conn()` 是 `pub(super)`），读取只经 `Query`，rusqlite 的类型不出 infra/db。
fn check_rusqlite(path: &str, place: &Place, analysis: &Analysis, out: &mut Vec<Violation>) {
    if matches!(place, Place::Infra { db: true }) {
        return;
    }
    if let Some(found) = RUSQLITE.find(&analysis.skeleton) {
        out.push(Violation {
            path: path.to_string(),
            line: line_at(&analysis.skeleton, found.start()),
            rule: "R3",
            message: "rusqlite 只允许出现在 infra/db，业务模块的 store 也不例外：业务写入只经 `Tx`，读取只经 `Query`（ARC-005、ADR-0028 第 8 条）".to_string(),
        });
    }
}

/// `use … Auditor as 别名`：别名也是同一个 trait。
static AUDITOR_ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bAuditor\s+as\s+([A-Za-z_][A-Za-z0-9_]*)").expect("正则有效"));

/// `impl [<泛型>] [[::]路径::]Auditor[<泛型>] for`，`Auditor` 也可以是 `use … as` 起的别名，
/// 路径里可以有宏里的 `$crate`。
fn auditor_impl_regex(aliases: &BTreeSet<String>) -> Regex {
    let names = std::iter::once("Auditor".to_string())
        .chain(aliases.iter().map(|alias| regex::escape(alias)))
        .collect::<Vec<_>>()
        .join("|");
    Regex::new(&format!(
        r"\bimpl\b\s*(?:<[^{{}};]*>)?\s*(?:::\s*)?(?:(?:\$crate|[A-Za-z_][A-Za-z0-9_]*)\s*::\s*)*(?:{names})\b\s*(?:<[^{{}};]*?>)?\s*\bfor\b"
    ))
    .expect("正则有效")
}

/// 类型定义：`struct X`、`enum X`、`union X`、`type X`、`trait X`。
static TYPE_DEFINITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(struct|enum|union|type|trait)\s+([A-Za-z_][A-Za-z0-9_]*)").expect("正则有效")
});

static IDENTIFIER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z_][A-Za-z0-9_]*").expect("正则有效"));

/// 把标识符拆成小写单词：按下划线与驼峰（`NoopAuditor`、`noop_auditor`、`NOOP_AUDITOR` 都得到 noop、auditor）。
fn identifier_words(identifier: &str) -> Vec<String> {
    let mut words = Vec::new();
    for part in identifier.split('_').filter(|part| !part.is_empty()) {
        let chars: Vec<char> = part.chars().collect();
        let mut current = String::new();
        for (index, &c) in chars.iter().enumerate() {
            let previous = index.checked_sub(1).map(|at| chars[at]);
            let next = chars.get(index + 1).copied();
            let boundary = match previous {
                Some(previous) => {
                    (previous.is_ascii_lowercase() || previous.is_ascii_digit())
                        && c.is_ascii_uppercase()
                        || previous.is_ascii_uppercase()
                            && c.is_ascii_uppercase()
                            && next.is_some_and(|n| n.is_ascii_lowercase())
                }
                None => false,
            };
            if boundary && !current.is_empty() {
                words.push(current.to_ascii_lowercase());
                current = String::new();
            }
            current.push(c);
        }
        if !current.is_empty() {
            words.push(current.to_ascii_lowercase());
        }
    }
    words
}

/// 标识符里有 audit 或 auditor 这个词，且紧挨着它的前一个或后一个词是“空实现”之类的词：
/// `NoopAuditor`、`auditor_disabled`、`skip_audit`、`NoAudit`。要求紧挨着，是为了不把
/// `audit_failure_during_migration_leaves_no_trace` 这样的长测试名当成违规。
fn is_noop_style_name(identifier: &str) -> bool {
    let words = identifier_words(identifier);
    words.iter().enumerate().any(|(index, word)| {
        (word == "auditor" || word == "audit")
            && [index.checked_sub(1), Some(index + 1)]
                .into_iter()
                .flatten()
                .filter_map(|neighbour| words.get(neighbour))
                .any(|neighbour| NOOP_WORDS.contains(&neighbour.as_str()))
    })
}

/// R7：`impl Auditor for` 与以 Auditor 结尾的类型定义只在 `modules/audit`（含它的测试代码）；
/// 任何地方都不得出现空实现式的命名。
fn check_auditors(
    path: &str,
    place: &Place,
    analysis: &Analysis,
    impl_regex: &Regex,
    out: &mut Vec<Violation>,
) {
    let in_audit = matches!(place, Place::Module { dir: "audit", .. });
    if !in_audit {
        for found in impl_regex.find_iter(&analysis.skeleton) {
            out.push(Violation {
                path: path.to_string(),
                line: line_at(&analysis.skeleton, found.start()),
                rule: "R7",
                message: "`impl Auditor for` 只允许出现在 modules/audit（含它的测试代码）：审计只有一个生产实现，测试用实现也放在 modules/audit/test_support.rs（LOG-003、ADR-0028 第 8 条）".to_string(),
            });
        }
        for captures in TYPE_DEFINITION.captures_iter(&analysis.skeleton) {
            let (keyword, name) = (&captures[1], captures.get(2).expect("名称分组存在"));
            let words = identifier_words(name.as_str());
            if words.last().is_none_or(|word| word != "auditor") {
                continue;
            }
            // infra/db 里的 `trait Auditor` 就是被实现的那个 trait 本身
            let the_trait = keyword == "trait"
                && name.as_str() == "Auditor"
                && matches!(place, Place::Infra { db: true });
            if the_trait {
                continue;
            }
            out.push(Violation {
                path: path.to_string(),
                line: line_at(&analysis.skeleton, name.start()),
                rule: "R7",
                message: format!(
                    "`{}` 定义了 Auditor 类型：以 Auditor 结尾的类型只允许定义在 modules/audit（含 test_support.rs）（LOG-003、ADR-0028 第 8 条）",
                    name.as_str()
                ),
            });
        }
    }
    let mut seen = HashSet::new();
    for found in IDENTIFIER.find_iter(&analysis.skeleton) {
        let identifier = found.as_str();
        if !identifier.to_ascii_lowercase().contains("audit") {
            continue;
        }
        if is_noop_style_name(identifier) && seen.insert(identifier) {
            out.push(Violation {
                path: path.to_string(),
                line: line_at(&analysis.skeleton, found.start()),
                rule: "R7",
                message: format!(
                    "`{identifier}` 是空实现式的 Auditor 或 audit 命名：审计没有空实现、关闭或跳过的路径，测试代码也不例外（LOG-003、ADR-0028 第 8 条）"
                ),
            });
        }
    }
}

/// 标识符或字符串里的审计开关字样：含 `audit`，或有 `journal`、`trail` 这样的同义单词；返回命中的词。
fn audit_switch_word(text: &str) -> Option<String> {
    if text.to_ascii_lowercase().contains("audit") {
        return Some("audit".to_string());
    }
    IDENTIFIER
        .find_iter(text)
        .flat_map(|found| identifier_words(found.as_str()))
        .find(|word| matches!(word.as_str(), "journal" | "trail"))
}

/// R8：配置契约里没有审计开关。字段名、类型名与 serde 名里出现审计字样即报错；注释与测试代码不算。
fn check_config_contract(path: &str, analysis: &Analysis, out: &mut Vec<Violation>) {
    let message = "配置契约里不得出现审计开关：审计不可关闭，没有任何配置项能影响它（LOG-003、ADR-0028 第 8 条）";
    for found in IDENTIFIER.find_iter(&analysis.skeleton) {
        if analysis.in_test(found.start()) {
            continue;
        }
        if let Some(word) = audit_switch_word(found.as_str()) {
            out.push(Violation {
                path: path.to_string(),
                line: line_at(&analysis.skeleton, found.start()),
                rule: "R8",
                message: format!("{message}；`{}` 含 {word}", found.as_str()),
            });
        }
    }
    for literal in &analysis.literals {
        if analysis.in_test(literal.offset) {
            continue;
        }
        if let Some(word) = audit_switch_word(&literal.text) {
            let at = literal.text.to_ascii_lowercase().find(&word).unwrap_or(0);
            out.push(Violation {
                path: path.to_string(),
                line: literal.line_of(at),
                rule: "R8",
                message: format!("{message}；字符串 `{}` 含 {word}", literal.text),
            });
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R11、R12：源文件访问、转码与网络类型的位置（ADR-0032）
// ---------------------------------------------------------------------------------------------

/// `Path` 上会访问文件系统的方法。`is_symlink` 内部是 `symlink_metadata`，是判断“是不是链接”最自然的写法，
/// 正是“不跟随链接、打开后复核”这条边界要拦的东西。
const PATH_FS_METHODS: &str = "exists|is_file|is_dir|is_symlink|metadata|symlink_metadata|canonicalize|read_link|read_dir|try_exists";

static STD_FS_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bstd\s*::\s*fs\b").expect("正则有效"));

/// `std::{…}` 分组的开头：分组里是否有 `fs` 要配对花括号后再看（`std::{io::{self}, fs}`）。
static STD_GROUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bstd\s*::\s*\{").expect("正则有效"));

static CORE_GROUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bcore\s*::\s*\{").expect("正则有效"));

static FS_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bfs\b").expect("正则有效"));

static PROCESS_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bprocess\b").expect("正则有效"));

/// `std::process`（路径、`use`）。
static STD_PROCESS_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bstd\s*::\s*process\b").expect("正则有效"));

/// 以 `process` 为一段的路径：`use std::process;` 之后的 `process::Command::new`。
static PROCESS_SEGMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bprocess\s*::").expect("正则有效"));

/// `Command`：`Command::new`、`use … Command`、类型标注（`std::process::Command` 的任何写法）。
static COMMAND_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bCommand\b").expect("正则有效"));

static NET_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bnet\b").expect("正则有效"));

/// 以 `fs` 为一段的路径：`fs::read`（`use std::fs;` 之后）、`cap_std::fs::File`、`tokio::fs::copy`、
/// `std::os::unix::fs::MetadataExt`。
static FS_SEGMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bfs\s*::").expect("正则有效"));

static FS_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:OpenOptions|BufReader|read_to_end|read_to_string)\b").expect("正则有效")
});

/// 方法调用形式：`path.exists()`、`Path::new(x).is_file ()`。
static FS_METHOD_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\.\s*(?:{PATH_FS_METHODS})\s*\(")).expect("正则有效"));

/// 路径调用形式：`Path::exists(&p)`、`std::path::PathBuf::canonicalize`、`.map(Path::is_file)`；
/// 用 `use … as` 起了别名的类型（`P::exists(&p)`）同样命中。
static FS_PATH_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"::\s*(?:{PATH_FS_METHODS})\b")).expect("正则有效"));

static BARE_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bFile\b").expect("正则有效"));

/// Zone.Identifier 的解析函数（D31）。`zone_identifier_raw`（只读原始字节）不在内（下划线是单词的一部分，`\b` 不成立）。
static ZONE_PARSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:parse_zone_identifier|zone_identifier|sanitize_zone_value)\b")
        .expect("正则有效")
});

/// 一条 `use` 声明的范围（`use` 里没有分号，到分号为止）。
static USE_STATEMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\buse\b[^;]*;").expect("正则有效"));

static ENCODING_RS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bencoding_rs\b").expect("正则有效"));

/// 网络与 HTTP 类 crate（R12）。作为路径的第一段（`reqwest::get`）或在 `use`、`extern crate` 里出现都算。
const NETWORK_CRATES: &str = "reqwest|hyper|ureq|isahc|surf|attohttpc|minreq|curl|libcurl|http|url|h2|httparse|tiny_http|actix_web|axum|warp|tokio|async_std|mio|socket2|native_tls|rustls|openssl";

static NETWORK_CRATE_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\b(?:{NETWORK_CRATES})\s*::")).expect("正则有效"));

static NETWORK_CRATE_USE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"\b(?:use|extern\s+crate)\s+(?:::)?(?:{NETWORK_CRATES})\b"
    ))
    .expect("正则有效")
});

static STD_NET_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:std|core)\s*::\s*net\b").expect("正则有效"));

/// 套接字与地址类型、Windows 的网络 API 与 libc 的套接字函数。
static NETWORK_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:TcpStream|TcpListener|UdpSocket|SocketAddr|SocketAddrV4|SocketAddrV6|IpAddr|Ipv4Addr|Ipv6Addr|ToSocketAddrs|WinSock|WinHttp|WinInet)\b|\bWin32\s*::\s*Networking\b|\blibc\s*::\s*(?:socket|connect|bind|listen|accept|getaddrinfo|sendto|recvfrom|send|recv)\b",
    )
    .expect("正则有效")
});

/// 骨架里 `open` 处的 `{` 配对的 `}` 的位置（骨架里字符串与注释已抹掉，花括号可以直接配对）。
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// `prefix::{ … word … }` 形式的分组导入里 `word` 出现的位置（`use std::{io, fs};`）。
fn grouped_word(text: &str, group: &Regex, word: &Regex) -> Vec<usize> {
    group
        .find_iter(text)
        .filter_map(|found| {
            let open = found.end() - 1;
            let close = matching_brace(text, open)?;
            word.find(&text[open..close]).map(|hit| open + hit.start())
        })
        .collect()
}

/// 偏移之前最近的非空白字符，以及它所在的单词（不是单词则为空串）。
fn previous_significant(text: &str, offset: usize) -> (Option<char>, String) {
    let before = text[..offset].trim_end();
    let last = before.chars().next_back();
    let word: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    (last, word)
}

/// 骨架里“不是路径一段、也不是枚举变体”的 `File`：`File::open(…)`、`let f: File`、`&mut File`、`Vec<File>`、
/// `-> File`、`impl Read for File`、`use … File`。`EntryType::File`、`Self::File`、变体声明 `File,` / `File { … }`、
/// 匹配分支 `File =>` 不算（`fs::File`、`std::fs::File` 由 `fs::` 的规则命中）。
fn bare_file_uses(text: &str) -> Vec<usize> {
    BARE_FILE
        .find_iter(text)
        .filter_map(|found| {
            // `X::File`：路径的一段（枚举变体）。
            if text[..found.start()].trim_end().ends_with("::") {
                return None;
            }
            let (previous, word) = previous_significant(text, found.start());
            let associated_call = text[found.end()..].trim_start().starts_with("::");
            let type_position = matches!(previous, Some(':' | '&' | '<' | '>'))
                || matches!(word.as_str(), "mut" | "for" | "impl" | "dyn" | "as" | "use");
            (associated_call || type_position).then_some(found.start())
        })
        .collect()
}

/// `process` 一词（结束于 `after_process`）之后紧跟 `::id`，即 `std::process::id`：只读本进程的编号，不启动子进程。
fn is_process_id(text: &str, after_process: usize) -> bool {
    let rest = text[after_process..].trim_start();
    let Some(rest) = rest.strip_prefix("::") else {
        return false;
    };
    rest.trim_start()
        .strip_prefix("id")
        .is_some_and(|tail| !tail.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
}

/// R11 的命中是哪一类：文件系统访问，还是启动子进程。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SourceHit {
    FileSystem,
    Process,
}

/// R11：`modules/ingest`、`modules/note`、`modules/parse`、`modules/extract` 的非测试代码不得直接访问文件系统，也不得启动子进程。
fn check_source_access(path: &str, place: &Place, analysis: &Analysis, out: &mut Vec<Violation>) {
    let Place::Module { dir, .. } = place else {
        return;
    };
    if !SOURCE_ONLY_MODULES.contains(dir) {
        return;
    }
    let text = &analysis.skeleton;
    let mut hits: Vec<(usize, String, SourceHit)> = Vec::new();
    for found in STD_FS_PATH.find_iter(text) {
        hits.push((found.start(), "std::fs".to_string(), SourceHit::FileSystem));
    }
    for offset in grouped_word(text, &STD_GROUP, &FS_WORD) {
        hits.push((offset, "std::{…fs…}".to_string(), SourceHit::FileSystem));
    }
    for found in FS_SEGMENT.find_iter(text) {
        hits.push((found.start(), "fs::".to_string(), SourceHit::FileSystem));
    }
    for found in FS_TOKEN.find_iter(text) {
        hits.push((
            found.start(),
            found.as_str().to_string(),
            SourceHit::FileSystem,
        ));
    }
    for found in FS_METHOD_CALL.find_iter(text) {
        let call = found.as_str().trim_start_matches('.').trim();
        hits.push((found.start(), call.to_string(), SourceHit::FileSystem));
    }
    for found in FS_PATH_CALL.find_iter(text) {
        let call = found.as_str().trim_start_matches("::").trim();
        hits.push((found.start(), call.to_string(), SourceHit::FileSystem));
    }
    for offset in bare_file_uses(text) {
        hits.push((offset, "File".to_string(), SourceHit::FileSystem));
    }
    // 子进程：这两个模块没有合法用途（打开外部程序、xdg-open、Shell 命令都是它们）。
    // 唯一的例外是 `std::process::id()`：只读本进程的编号，不启动任何东西（导入的退避抖动用它错开几个进程的节奏）
    for found in STD_PROCESS_PATH.find_iter(text) {
        if !is_process_id(text, found.end()) {
            hits.push((
                found.start(),
                "std::process".to_string(),
                SourceHit::Process,
            ));
        }
    }
    for offset in grouped_word(text, &STD_GROUP, &PROCESS_WORD) {
        if !is_process_id(text, offset + "process".len()) {
            hits.push((offset, "std::{…process…}".to_string(), SourceHit::Process));
        }
    }
    for found in PROCESS_SEGMENT.find_iter(text) {
        if !is_process_id(text, found.start() + "process".len()) {
            hits.push((found.start(), "process::".to_string(), SourceHit::Process));
        }
    }
    for found in COMMAND_WORD.find_iter(text) {
        hits.push((found.start(), "Command".to_string(), SourceHit::Process));
    }
    hits.sort();
    let mut reported_lines = BTreeSet::new();
    for (offset, what, kind) in hits {
        if analysis.in_test(offset) {
            continue;
        }
        let line = line_at(text, offset);
        if reported_lines.insert(line) {
            let message = match kind {
                SourceHit::FileSystem => format!(
                    "导入、随手记、解析与抽取模块不得直接访问文件系统（`{what}`）：源文件只经 `clairmap_platform::source` 访问，它统一做“不跟随链接、打开后复核”，解析只经对象存储取数、抽取只读库里的 IR；没有逃生口（SBX-001、ADR-0032、ADR-0034）"
                ),
                SourceHit::Process => format!(
                    "导入、随手记、解析与抽取模块不得启动子进程（`{what}`）：它们没有合法用途，打开外部程序、`xdg-open`、Shell 命令都在各自的适配层与平台层里，沙箱 worker 只经 `infra/sandbox` 启动；没有逃生口（ADR-0032、ADR-0034）"
                ),
            };
            out.push(Violation {
                path: path.to_string(),
                line,
                rule: "R11",
                message,
            });
        }
    }
}

/// R11（D31）：Zone.Identifier 的解析函数只有 [`ZONE_PARSE_FILE`] 的非测试代码可以调用 `parse_zone_identifier`，
/// 并且恰好一处；`zone_identifier` 与 `sanitize_zone_value` 在平台层的源文件访问层之外一律禁止。
/// 对 `crates/` 下的全部 `.rs` 生效（不只是导入与随手记）：适配层与别的业务模块自己解析下载来源，
/// 同样会绕过“只在一个调用点解析并保存原始字节”。
fn check_zone_parsing(path: &str, analysis: &Analysis, out: &mut Vec<Violation>) {
    if path == SOURCE_ACCESS_FILE || path.starts_with(SOURCE_ACCESS_DIR) {
        // 定义这些函数的平台层
        return;
    }
    let text = &analysis.skeleton;
    let imports: Vec<(usize, usize)> = USE_STATEMENT
        .find_iter(text)
        .map(|found| (found.start(), found.end()))
        .collect();
    let in_import = |offset: usize| {
        imports
            .iter()
            .any(|(start, end)| (*start..*end).contains(&offset))
    };
    let mut call_lines = Vec::new();
    for found in ZONE_PARSE.find_iter(text) {
        if analysis.in_test(found.start()) {
            continue;
        }
        let name = found.as_str();
        let line = line_at(text, found.start());
        if name == "parse_zone_identifier" && path == ZONE_PARSE_FILE {
            // 唯一调用点：`use` 导入不算调用；用 `as` 起别名会让后面的调用看不出来，不允许
            let rest = text[found.end()..].trim_start();
            let aliased = rest
                .strip_prefix("as")
                .is_some_and(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c == '_'));
            if aliased {
                out.push(Violation {
                    path: path.to_string(),
                    line,
                    rule: "R11",
                    message: "`parse_zone_identifier` 不得用 `as` 起别名：别名会让调用点绕过检查，唯一调用点要用原名写出来（D31、ADR-0032）".to_string(),
                });
            } else if !in_import(found.start()) {
                call_lines.push(line);
            }
            continue;
        }
        let message = if name == "parse_zone_identifier" {
            format!(
                "`parse_zone_identifier` 只准在 {ZONE_PARSE_FILE} 的非测试代码里调用（整个核心里 Zone.Identifier 解析的唯一调用点，它同时保存原始字节）；这里不得调用（D31、ADR-0032）"
            )
        } else {
            format!(
                "不得使用 `{name}`：读取加解析的组合函数会丢掉原始字节，清洗只在解析函数里做；平台层之外 Zone.Identifier 的解析只经 {ZONE_PARSE_FILE} 里 `parse_zone_identifier` 的唯一调用点（D31、ADR-0032）"
            )
        };
        out.push(Violation {
            path: path.to_string(),
            line,
            rule: "R11",
            message,
        });
    }
    if path == ZONE_PARSE_FILE && !analysis.test_file {
        match call_lines.as_slice() {
            [_] => {}
            [] => out.push(Violation {
                path: path.to_string(),
                line: 1,
                rule: "R11",
                message: format!(
                    "{ZONE_PARSE_FILE} 里找不到 `parse_zone_identifier` 的调用：它是整个核心里 Zone.Identifier 解析的唯一调用点，必须恰好有一处；调用点挪了位置，请同步 xtask/src/storage_rules.rs 的 ZONE_PARSE_FILE（D31、ADR-0032）"
                ),
            }),
            [_, extra @ ..] => {
                for line in extra {
                    out.push(Violation {
                        path: path.to_string(),
                        line: *line,
                        rule: "R11",
                        message: "`parse_zone_identifier` 在这个文件里只能调用一次（整个核心里唯一的调用点，它同时保存原始字节）；第二处调用绕开了这条约束（D31、ADR-0032）".to_string(),
                    });
                }
            }
        }
    }
}

/// R12：`encoding_rs` 只准出现在 `clairmap-core/src/text.rs` 与 `clairmap-worker/src/kinds/text/encoding.rs`；源文件访问层不得引用网络类型。
fn check_text_and_network(path: &str, analysis: &Analysis, out: &mut Vec<Violation>) {
    let text = &analysis.skeleton;
    if path != ENCODING_FILE && path != WORKER_ENCODING_FILE {
        for found in ENCODING_RS.find_iter(text) {
            out.push(Violation {
                path: path.to_string(),
                line: line_at(text, found.start()),
                rule: "R12",
                message: format!(
                    "`encoding_rs` 只准出现在 {ENCODING_FILE}（输入转码与终端安全显示集中在 `clairmap_core::text`，适配层与各模块共用）\
                     与 {WORKER_ENCODING_FILE}（worker 一侧文本类文档的编码识别与流式解码）（ADR-0032、ADR-0035）"
                ),
            });
        }
    }
    if path != SOURCE_ACCESS_FILE && !path.starts_with(SOURCE_ACCESS_DIR) {
        return;
    }
    for (line, what) in network_hits(text, false) {
        out.push(Violation {
            path: path.to_string(),
            line,
            rule: "R12",
            message: format!(
                "源文件访问层不得引用网络类型（`{what}`）：Zone.Identifier 里的 URL 只当字符串，绝不访问（PRS-005、红线 3、ADR-0032）；没有逃生口"
            ),
        });
    }
}

/// 骨架里引用网络类型的位置（每行至多一处）：`std::net` / `core::net`（含分组导入）、套接字与地址类型、
/// 网络与 HTTP 类 crate；`with_tls` 时再加 TLS 与证书类 crate（R15）。
fn network_hits(text: &str, with_tls: bool) -> Vec<(usize, String)> {
    let mut hits: Vec<(usize, String)> = Vec::new();
    let tls = with_tls
        .then(|| TLS_CRATE_PATH.find_iter(text))
        .into_iter()
        .flatten();
    for found in STD_NET_PATH
        .find_iter(text)
        .chain(NETWORK_CRATE_PATH.find_iter(text))
        .chain(NETWORK_CRATE_USE.find_iter(text))
        .chain(NETWORK_ITEM.find_iter(text))
        .chain(tls)
    {
        hits.push((found.start(), found.as_str().trim().to_string()));
    }
    for group in [&STD_GROUP, &CORE_GROUP] {
        for offset in grouped_word(text, group, &NET_WORD) {
            hits.push((offset, "std::{…net…}".to_string()));
        }
    }
    hits.sort();
    let mut reported_lines = BTreeSet::new();
    hits.into_iter()
        .filter_map(|(offset, what)| {
            let line = line_at(text, offset);
            reported_lines.insert(line).then_some((line, what))
        })
        .collect()
}

/// R15：核心与适配层里，网络类型只准出现在语义分析模块（`modules/llm`）；测试代码也不例外，没有逃生口。
fn check_network_confinement(path: &str, analysis: &Analysis, out: &mut Vec<Violation>) {
    if !NETWORK_FREE_CRATES
        .iter()
        .any(|krate| path.starts_with(krate))
        || path.starts_with(LLM_MODULE_DIR)
        || path == LLM_MODULE_FILE
    {
        return;
    }
    for (line, what) in network_hits(&analysis.skeleton, true) {
        out.push(Violation {
            path: path.to_string(),
            line,
            rule: "R15",
            message: format!(
                "网络类型只准出现在 {LLM_MODULE_DIR}（`{what}`）：出机只有语义分析模块的出机闸门一条路，\
                 别处需要模型能力请调用 `modules::llm` 的公开接口（LLM-002、ADR-0041）；没有逃生口"
            ),
        });
    }
}

// ---------------------------------------------------------------------------------------------
// R13、R14：核心不启动子进程；沙箱启动与自施加的调用点（ADR-0034）
// ---------------------------------------------------------------------------------------------

/// `process::Command`（含 `std::process::Command`、`use std::process::Command`）。
static PROCESS_COMMAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bprocess\s*::\s*Command\b").expect("正则有效"));

/// `process::{ … }` 分组导入的开头。
static PROCESS_GROUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bprocess\s*::\s*\{").expect("正则有效"));

/// `process::*` 通配导入：会把 `Command` 不留痕迹地带进来。
static PROCESS_GLOB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bprocess\s*::\s*\*").expect("正则有效"));

/// `std::process as 别名`：之后的 `别名::Command` 看不出来。
static STD_PROCESS_ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bstd\s*::\s*process\s+as\b").expect("正则有效"));

/// R13：`clairmap-core` 的非测试代码不得出现 `std::process::Command`。
fn check_core_process(path: &str, analysis: &Analysis, out: &mut Vec<Violation>) {
    if !path.starts_with(CORE_CRATE) {
        return;
    }
    let text = &analysis.skeleton;
    let mut hits: Vec<(usize, String)> = Vec::new();
    for found in PROCESS_COMMAND.find_iter(text) {
        hits.push((found.start(), "process::Command".to_string()));
    }
    for offset in grouped_word(text, &PROCESS_GROUP, &COMMAND_WORD) {
        hits.push((offset, "process::{…Command…}".to_string()));
    }
    for found in PROCESS_GLOB.find_iter(text) {
        hits.push((found.start(), "process::*".to_string()));
    }
    for found in STD_PROCESS_ALIAS.find_iter(text) {
        hits.push((found.start(), "std::process as".to_string()));
    }
    report_hits(path, analysis, hits, "R13", out, |what| {
        format!(
            "核心不得启动子进程（`{what}`）：核心启动的子进程只有沙箱 worker，经 `infra/sandbox` 调用平台层的 `sandbox::launch`，\
             它负责句柄白名单、环境与子进程创建锁；没有逃生口（SBX-001、ADR-0034）"
        )
    });
}

/// `sandbox::launch`、`sandbox::launch_unconfined`（路径、`use`）。
static SANDBOX_LAUNCH_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bsandbox\s*::\s*(?:launch|launch_unconfined)\b").expect("正则有效")
});

/// `sandbox::{ … }` 分组导入的开头。
static SANDBOX_GROUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bsandbox\s*::\s*\{").expect("正则有效"));

static LAUNCH_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:launch|launch_unconfined)\b").expect("正则有效"));

/// `sandbox::*` 通配导入。
static SANDBOX_GLOB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bsandbox\s*::\s*\*").expect("正则有效"));

/// `… sandbox as 别名`。
static SANDBOX_ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bsandbox\s+as\b").expect("正则有效"));

/// 带 `pub` 的 `use`（含 `pub(crate)`、`pub(super)`）：再导出。
static PUB_USE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bpub\s*(?:\([^)]*\))?\s*use\b[^;]*;").expect("正则有效"));

/// `sandbox::confine` 里的函数（平台门面 `sandbox.rs` 的 `confine` 模块）。
const CONFINE_FNS: &str = "first_line|lock_down|list_fds|fd_self_check|path_self_check|net_self_check|probe_roots|exit_reserved";

static CONFINE_FN_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"\bconfine\s*::\s*(?:{CONFINE_FNS})\b")).expect("正则有效")
});

static CONFINE_GROUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bconfine\s*::\s*\{").expect("正则有效"));

static CONFINE_FN_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\b(?:{CONFINE_FNS})\b")).expect("正则有效"));

/// `confine::*` 通配导入。
static CONFINE_GLOB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bconfine\s*::\s*\*").expect("正则有效"));

/// `… confine as 别名`。
static CONFINE_ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bconfine\s+as\b").expect("正则有效"));

/// R14：沙箱启动函数只在核心的 `infra/sandbox` 里调用，`confine` 的函数只在 `clairmap-worker` 里调用。
fn check_sandbox_call_sites(path: &str, analysis: &Analysis, out: &mut Vec<Violation>) {
    if path.starts_with(PLATFORM_CRATE) {
        // 定义它们的平台 crate
        return;
    }
    let text = &analysis.skeleton;
    let launch_allowed = path == SANDBOX_LAUNCH_FILE || path.starts_with(SANDBOX_LAUNCH_DIR);
    let mut launch_hits: Vec<(usize, String)> = Vec::new();
    if launch_allowed {
        // 允许调用的地方也不得再导出：再导出等于把调用点挪到了别处
        for found in PUB_USE.find_iter(text) {
            if let Some(word) = LAUNCH_WORD.find(found.as_str()) {
                launch_hits.push((found.start() + word.start(), "pub use … launch".to_string()));
            }
        }
    } else {
        for found in SANDBOX_LAUNCH_PATH.find_iter(text) {
            launch_hits.push((found.start(), found.as_str().split_whitespace().collect()));
        }
        for offset in grouped_word(text, &SANDBOX_GROUP, &LAUNCH_WORD) {
            launch_hits.push((offset, "sandbox::{…launch…}".to_string()));
        }
        for found in SANDBOX_GLOB.find_iter(text) {
            launch_hits.push((found.start(), "sandbox::*".to_string()));
        }
        for found in SANDBOX_ALIAS.find_iter(text) {
            launch_hits.push((found.start(), "sandbox as".to_string()));
        }
    }
    report_hits(path, analysis, launch_hits, "R14", out, |what| {
        format!(
            "沙箱启动函数只准在 {SANDBOX_LAUNCH_DIR} 的非测试代码里调用，且不得再导出（`{what}`）：worker 的启动、读回与等级判定\
             集中在 broker 一处；通配导入与模块别名会藏起调用点，同样不行；没有逃生口（SBX-001、ADR-0034）"
        )
    });
    if path.starts_with(WORKER_CRATE) {
        return;
    }
    let mut confine_hits: Vec<(usize, String)> = Vec::new();
    for found in CONFINE_FN_PATH.find_iter(text) {
        confine_hits.push((found.start(), found.as_str().split_whitespace().collect()));
    }
    for offset in grouped_word(text, &CONFINE_GROUP, &CONFINE_FN_WORD) {
        confine_hits.push((offset, "confine::{…}".to_string()));
    }
    for found in CONFINE_GLOB.find_iter(text) {
        confine_hits.push((found.start(), "confine::*".to_string()));
    }
    for found in CONFINE_ALIAS.find_iter(text) {
        confine_hits.push((found.start(), "confine as".to_string()));
    }
    report_hits(path, analysis, confine_hits, "R14", out, |what| {
        format!(
            "`sandbox::confine` 的函数只准由 {WORKER_CRATE} 调用（`{what}`）：它们是 worker 在自己进程里的自施加与自检，\
             在核心或适配层里调用会锁死或结束调用者自己；没有逃生口（SBX-001、ADR-0034）"
        )
    });
}

/// 把命中按行去重后报出来；测试代码里的命中跳过。
fn report_hits(
    path: &str,
    analysis: &Analysis,
    mut hits: Vec<(usize, String)>,
    rule: &'static str,
    out: &mut Vec<Violation>,
    message: impl Fn(&str) -> String,
) {
    hits.sort();
    let text = &analysis.skeleton;
    let mut reported_lines = BTreeSet::new();
    for (offset, what) in hits {
        if analysis.in_test(offset) {
            continue;
        }
        let line = line_at(text, offset);
        if reported_lines.insert(line) {
            out.push(Violation {
                path: path.to_string(),
                line,
                rule,
                message: message(&what),
            });
        }
    }
}

/// 检查一组文件，返回按（文件、行号、规则）排序的违规。
pub(crate) fn check_files(files: &[SourceFile]) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut unknown_modules: BTreeMap<String, String> = BTreeMap::new();
    let mut analyzed = Vec::new();
    for file in files {
        let place = classify(&file.path);
        if let Place::UnknownModule(name) = &place {
            unknown_modules
                .entry(name.clone())
                .or_insert_with(|| file.path.clone());
        }
        if let Some(analysis) = analyze(file) {
            analyzed.push((file, place, analysis));
        }
    }
    // `#[cfg(test)] mod x;` 声明的外部文件整体是测试代码
    let mut test_files = HashSet::new();
    let mut test_dirs = Vec::new();
    for (file, _, analysis) in &analyzed {
        for (candidate, is_dir) in declared_test_paths(&file.path, &analysis.test_mod_declarations)
        {
            if is_dir {
                test_dirs.push(candidate);
            } else {
                test_files.insert(candidate);
            }
        }
    }
    for (file, _, analysis) in &mut analyzed {
        if test_files.contains(&file.path) || test_dirs.iter().any(|dir| file.path.starts_with(dir))
        {
            analysis.test_file = true;
        }
    }
    // 全工作区范围的信息：已登记的表名，`Auditor` 的别名（在一个文件里 `pub use … as`，在另一个文件里实现）
    let registered = registered_tables(&analyzed);
    let aliases: BTreeSet<String> = analyzed
        .iter()
        .filter(|(_, _, analysis)| analysis.is_rust)
        .flat_map(|(_, _, analysis)| {
            AUDITOR_ALIAS
                .captures_iter(&analysis.skeleton)
                .map(|captures| captures[1].to_string())
        })
        .filter(|alias| alias != "_" && alias != "Auditor")
        .collect();
    let impl_regex = auditor_impl_regex(&aliases);
    for (file, place, analysis) in &analyzed {
        if *place != Place::Elsewhere {
            check_tables(&file.path, place, analysis, &registered, &mut out);
            check_primary_keys(&file.path, place, analysis, &mut out);
        }
        check_transactions(&file.path, place, analysis, &mut out);
        if analysis.is_rust {
            check_rusqlite(&file.path, place, analysis, &mut out);
            check_source_access(&file.path, place, analysis, &mut out);
            check_zone_parsing(&file.path, analysis, &mut out);
            check_text_and_network(&file.path, analysis, &mut out);
            check_network_confinement(&file.path, analysis, &mut out);
            check_core_process(&file.path, analysis, &mut out);
            check_sandbox_call_sites(&file.path, analysis, &mut out);
            check_auditors(&file.path, place, analysis, &impl_regex, &mut out);
            if is_config_file(&file.path) {
                check_config_contract(&file.path, analysis, &mut out);
            }
        }
        for (line, message) in &analysis.bad_allows {
            out.push(Violation {
                path: file.path.clone(),
                line: *line,
                rule: "R0",
                message: message.clone(),
            });
        }
    }
    for (name, path) in unknown_modules {
        out.push(Violation {
            path,
            line: 1,
            rule: "R1",
            message: format!(
                "模块目录 `{name}` 没有登记：新模块须先在 ADR-0027 登记表前缀，并加入 xtask/src/storage_rules.rs 的模块表，规则才能检查它（ARC-005）"
            ),
        });
    }
    out.sort_by(|a, b| (a.path.as_str(), a.line, a.rule).cmp(&(b.path.as_str(), b.line, b.rule)));
    out
}

/// 读取 `crates/` 下的全部 `.rs` 与 `.sql` 文件并检查；违规按“文件:行号 [规则] 说明”追加到 `errors`。
pub(crate) fn check_workspace(root: &Path, errors: &mut Vec<String>) -> Result<()> {
    let mut paths = Vec::new();
    crate::collect_files(&root.join("crates"), "rs", &mut paths)?;
    crate::collect_files(&root.join("crates"), "sql", &mut paths)?;
    let mut files = Vec::new();
    for path in paths {
        let text =
            fs::read_to_string(&path).with_context(|| format!("读取 {} 失败", path.display()))?;
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        files.push(SourceFile {
            path: relative,
            text,
        });
    }
    if !files.iter().any(|file| file.path == CONFIG_CONTRACT) {
        errors.push(format!(
            "找不到配置契约 {CONFIG_CONTRACT}，LOG-003 的“没有审计开关”检查无法执行；若文件改了位置，请同步 xtask/src/storage_rules.rs"
        ));
    }
    if !files.iter().any(|file| file.path.starts_with(CORE_SRC)) {
        errors.push(format!(
            "找不到核心引擎源码目录 {CORE_SRC}：表前缀、rusqlite 与事务控制、Auditor 的规则都按这个路径判断文件的位置，\
             目录改名后规则会静默失效；请同步 xtask/src/storage_rules.rs 的 CORE_SRC（ARC-005）"
        ));
    }
    // R11、R12 按路径判断文件的位置：文件改了名或挪了位置，规则会静默失效，所以它们在场时要求关键文件还在。
    if files.iter().any(|file| file.path.starts_with(CORE_SRC))
        && !files.iter().any(|file| file.path == ENCODING_FILE)
    {
        errors.push(format!(
            "找不到 {ENCODING_FILE}：R12（`encoding_rs` 只准出现在这个文件）按这个路径判断；文件改了位置，请同步 xtask/src/storage_rules.rs 的 ENCODING_FILE（ADR-0032）"
        ));
    }
    if files.iter().any(|file| file.path.starts_with(WORKER_SRC))
        && !files.iter().any(|file| file.path == WORKER_ENCODING_FILE)
    {
        errors.push(format!(
            "找不到 {WORKER_ENCODING_FILE}：R12（worker 一侧 `encoding_rs` 只准出现在这个文件）按这个路径判断；文件改了位置，请同步 xtask/src/storage_rules.rs 的 WORKER_ENCODING_FILE（ADR-0035 D52）"
        ));
    }
    if files.iter().any(|file| file.path.starts_with(PLATFORM_SRC))
        && !files
            .iter()
            .any(|file| file.path == SOURCE_ACCESS_FILE || file.path.starts_with(SOURCE_ACCESS_DIR))
    {
        errors.push(format!(
            "找不到 {SOURCE_ACCESS_FILE}：R12（源文件访问层不得引用网络类型）按这个路径判断；文件改了位置，请同步 xtask/src/storage_rules.rs 的 SOURCE_ACCESS_FILE（ADR-0032）"
        ));
    }
    errors.extend(check_files(&files).iter().map(Violation::render));
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::{
        CONFIG_CONTRACT, Place, SourceFile, Violation, check_files, check_workspace, classify,
        identifier_words,
    };

    fn files(list: &[(&str, &str)]) -> Vec<SourceFile> {
        list.iter()
            .map(|(path, text)| SourceFile {
                path: (*path).to_string(),
                text: (*text).to_string(),
            })
            .collect()
    }

    fn violations(list: &[(&str, &str)]) -> Vec<Violation> {
        check_files(&files(list))
    }

    fn rules(list: &[(&str, &str)]) -> Vec<&'static str> {
        violations(list).into_iter().map(|v| v.rule).collect()
    }

    const PROJECT_STORE: &str = "crates/clairmap-core/src/modules/project/store/mod.rs";
    const AUDIT_STORE: &str = "crates/clairmap-core/src/modules/audit/store/mod.rs";
    const DB: &str = "crates/clairmap-core/src/infra/db/mod.rs";

    #[test]
    fn arc_005_classify_maps_paths_to_places() {
        assert_eq!(
            classify("crates/clairmap-core/src/modules/audit.rs"),
            Place::Module {
                dir: "audit",
                key: Some("aud"),
            }
        );
        assert_eq!(
            classify("crates/clairmap-core/src/modules/audit/store.rs"),
            Place::Module {
                dir: "audit",
                key: Some("aud"),
            }
        );
        assert_eq!(
            classify("crates/clairmap-core/src/modules/audit/store/mod.rs"),
            Place::Module {
                dir: "audit",
                key: Some("aud"),
            }
        );
        assert_eq!(
            classify("crates/clairmap-core/src/modules/audit/migrations/global_0001.sql"),
            Place::Module {
                dir: "audit",
                key: Some("aud"),
            }
        );
        assert_eq!(
            classify("crates/clairmap-core/src/modules/llm/mod.rs"),
            Place::Module {
                dir: "llm",
                key: Some("llm"),
            }
        );
        assert_eq!(
            classify("crates/clairmap-core/src/modules/mod.rs"),
            Place::ModulesRoot
        );
        assert_eq!(
            classify("crates/clairmap-core/src/modules/stats/mod.rs"),
            Place::UnknownModule("stats".to_string())
        );
        assert_eq!(
            classify("crates/clairmap-core/src/infra/db.rs"),
            Place::Infra { db: true }
        );
        assert_eq!(
            classify("crates/clairmap-core/src/infra/db/migrations/sys_0001.sql"),
            Place::Infra { db: true }
        );
        // `infra/dbx` 不是 `infra/db`
        assert_eq!(
            classify("crates/clairmap-core/src/infra/dbx/mod.rs"),
            Place::Infra { db: false }
        );
        assert_eq!(
            classify("crates/clairmap-core/src/infra/hlc.rs"),
            Place::Infra { db: false }
        );
        assert_eq!(
            classify("crates/clairmap-core/src/doctor.rs"),
            Place::CoreOther
        );
        assert_eq!(
            classify("crates/clairmap-core/tests/x.rs"),
            Place::Elsewhere
        );
        assert_eq!(
            classify("crates/clairmap-cli/src/main.rs"),
            Place::Elsewhere
        );
    }

    #[test]
    fn arc_005_clean_tree_passes() {
        let list = [
            (
                "crates/clairmap-core/src/infra/db/mod.rs",
                "use rusqlite::Connection;\nconst S: &str = \"SELECT * FROM sys_meta\";\nfn t(c: &mut Connection) { let _ = c.transaction(); c.execute_batch(\"BEGIN IMMEDIATE\").ok(); }",
            ),
            (
                "crates/clairmap-core/src/infra/db/migrations/job_0001.sql",
                "CREATE TABLE job_task (id TEXT PRIMARY KEY, state TEXT NOT NULL) STRICT;\nCREATE INDEX job_task_state ON job_task(state);",
            ),
            (
                AUDIT_STORE,
                "use crate::infra::db::Tx;\nconst Q: &str = \"INSERT INTO aud_event (seq) VALUES (1)\";\nfn w(tx: &mut Tx) { tx.execute(Q, &[]).ok(); tx.query_all(\"SELECT seq FROM aud_event\", &[], |_| Ok(())).ok(); }",
            ),
            (
                "crates/clairmap-core/src/modules/audit/mod.rs",
                "mod store;\nstruct SqlAuditor;\nimpl Auditor for SqlAuditor {}",
            ),
            (
                "crates/clairmap-core/src/modules/audit/migrations/global_0001.sql",
                "CREATE TABLE aud_event (seq INTEGER PRIMARY KEY, x TEXT) STRICT;\nCREATE INDEX aud_event_x ON aud_event(x);\nCREATE TRIGGER aud_event_no_update BEFORE UPDATE ON aud_event\nBEGIN SELECT RAISE(ABORT, 'aud_event is append-only'); END;",
            ),
            (
                "crates/clairmap-core/src/modules/project/mod.rs",
                "mod store;",
            ),
            (
                "crates/clairmap-core/src/modules/project/migrations/global_0001.sql",
                "-- 注释里提到 aud_event 不算\nCREATE TABLE prj_registry (id TEXT PRIMARY KEY);",
            ),
        ];
        assert_eq!(violations(&list), vec![]);
    }

    #[test]
    fn arc_005_cross_module_table_reference_is_rejected() {
        // Rust 里的 SQL 字面量
        let found = violations(&[(
            PROJECT_STORE,
            "use crate::infra::db::Tx;\nconst Q: &str = \"INSERT INTO aud_event (seq) VALUES (1)\";",
        )]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, "R1");
        assert_eq!(found[0].line, 2);
        assert!(found[0].message.contains("aud_event"));
        assert!(found[0].message.contains("audit"));
        // 迁移文件
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/graph/migrations/project_0001.sql",
                "CREATE TABLE grf_entity (id TEXT, d TEXT REFERENCES ing_document(id));"
            )]),
            vec!["R1"]
        );
        // 视图与 JOIN
        assert_eq!(
            rules(&[(
                PROJECT_STORE,
                "fn q() -> &'static str { \"SELECT * FROM prj_a JOIN grf_b ON prj_a.id = grf_b.id\" }"
            )]),
            vec!["R1"]
        );
    }

    #[test]
    fn arc_005_infra_tables_belong_to_infra_and_infra_stays_off_module_tables() {
        // 模块不得引用 sys_、job_ 表
        for table in ["sys_hlc_state", "job_task"] {
            let found = violations(&[(
                PROJECT_STORE,
                &format!("const Q: &str = \"SELECT * FROM {table}\";"),
            )]);
            assert_eq!(found.len(), 1, "{table}：{found:?}");
            assert_eq!(found[0].rule, "R1");
            assert!(found[0].message.contains("infra"), "{}", found[0].message);
        }
        // infra 不得引用业务模块的表
        let found = violations(&[(DB, "const Q: &str = \"SELECT * FROM aud_event\";")]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, "R1");
        assert!(found[0].message.contains("infra"));
        // infra 自己的两个前缀都行，包括 infra 里的其他文件
        assert_eq!(
            rules(&[
                (
                    DB,
                    "const Q: &str = \"SELECT * FROM sys_hlc_state, job_task\";"
                ),
                (
                    "crates/clairmap-core/src/infra/hlc.rs",
                    "const Q: &str = \"UPDATE sys_hlc_state SET v = 1\";"
                ),
            ]),
            Vec::<&str>::new()
        );
        // 核心引擎的其余文件（命令层等）不写表引用
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/commands/x.rs",
                "const Q: &str = \"SELECT * FROM prj_registry\";"
            )]),
            vec!["R1"]
        );
    }

    #[test]
    fn arc_005_schema_qualified_references_are_still_references() {
        assert_eq!(
            rules(&[(
                PROJECT_STORE,
                "const Q: &str = \"SELECT * FROM main.aud_event\";"
            )]),
            vec!["R1"]
        );
        assert_eq!(
            rules(&[(
                PROJECT_STORE,
                "const Q: &str = \"SELECT * FROM prj_a, temp.aud_event\";"
            )]),
            vec!["R1"]
        );
    }

    #[test]
    fn arc_005_columns_parameters_comments_and_values_are_not_table_references() {
        let sql = "-- aud_event 只在注释里\n\
                   CREATE TABLE prj_run (\n\
                     id TEXT PRIMARY KEY,\n\
                     state TEXT NOT NULL DEFAULT 'job_done'  /* 块注释里的 ing_batch */\n\
                   ) STRICT;\n\
                   SELECT r.job_id, r.sys_flag FROM prj_run AS r WHERE r.id = :job_id OR r.id = @sys_id OR r.id = $ing_id;";
        assert_eq!(
            violations(&[(
                "crates/clairmap-core/src/modules/project/migrations/project_0001.sql",
                sql
            )]),
            vec![]
        );
        // Rust 里：注释、普通字符串、格式化占位符都不算
        assert_eq!(
            violations(&[(
                PROJECT_STORE,
                "// SELECT * FROM aud_event\n\
                 fn f(job_id: u32) -> String {\n\
                     let msg = \"job_id 不存在，ing_batch 已跳过\";\n\
                     format!(\"SELECT * FROM prj_run WHERE id = {job_id}\") + msg\n\
                 }"
            )]),
            vec![]
        );
    }

    #[test]
    fn arc_005_ddl_names_need_the_module_prefix() {
        let migration = |dir: &str, sql: &str| {
            rules(&[(
                &format!("crates/clairmap-core/src/modules/{dir}/migrations/project_0001.sql"),
                sql,
            )])
        };
        assert_eq!(
            migration("note", "CREATE TABLE notes (id TEXT);"),
            vec!["R2"]
        );
        assert_eq!(
            migration(
                "note",
                "CREATE TABLE nte_note (id TEXT);\nCREATE INDEX idx_note ON nte_note(id);"
            ),
            vec!["R2"]
        );
        assert_eq!(
            migration(
                "note",
                "CREATE TABLE nte_note (id TEXT);\nCREATE TRIGGER trg BEFORE INSERT ON nte_note BEGIN SELECT 1; END;"
            ),
            vec!["R2"]
        );
        assert_eq!(migration("note", "CREATE VIEW v AS SELECT 1;"), vec!["R2"]);
        assert_eq!(
            migration("search", "CREATE VIRTUAL TABLE fts USING fts5(body);"),
            vec!["R2"]
        );
        // 前缀对但属于别的模块：只报一次，且是 R2
        assert_eq!(
            migration("note", "CREATE TABLE prj_note (id TEXT);"),
            vec!["R2"]
        );
        // 合规
        assert_eq!(
            migration(
                "search",
                "CREATE TABLE IF NOT EXISTS sch_block_map (rid INTEGER PRIMARY KEY, block_id TEXT NOT NULL UNIQUE) STRICT;\nCREATE VIRTUAL TABLE sch_fts USING fts5(body, tokenize = 'unicode61');\nCREATE UNIQUE INDEX IF NOT EXISTS sch_block_map_block ON sch_block_map(block_id);"
            ),
            Vec::<&str>::new()
        );
        // Rust 里的 DDL 同样检查
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/store.rs",
                "const D: &str = \"CREATE TABLE notes (id TEXT)\";"
            )]),
            vec!["R2"]
        );
        // 英文句子不是 DDL
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/store.rs",
                "const E: &str = \"create index failed, delete rows first\";"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn arc_005_infra_ddl_uses_sys_or_job_and_other_places_cannot_create_tables() {
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/infra/db/migrations/global_0001.sql",
                "CREATE TABLE sys_migration (module TEXT, version INTEGER);\nCREATE TABLE job_task (id TEXT);"
            )]),
            Vec::<&str>::new()
        );
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/infra/db/migrations/global_0001.sql",
                "CREATE TABLE migration (module TEXT);"
            )]),
            vec!["R2"]
        );
        let found = violations(&[(
            "crates/clairmap-core/src/commands/x.rs",
            "const D: &str = \"CREATE TABLE x (id TEXT)\";",
        )]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, "R2");
        assert!(found[0].message.contains("modules"));
    }

    #[test]
    fn arc_005_modules_without_a_registered_prefix_cannot_create_tables() {
        let dir = "report";
        let found = violations(&[(
            &format!("crates/clairmap-core/src/modules/{dir}/migrations/project_0001.sql"),
            "CREATE TABLE rpt_call (id TEXT);",
        )]);
        assert_eq!(found.len(), 1, "{dir}：{found:?}");
        assert_eq!(found[0].rule, "R2");
        assert!(
            found[0].message.contains("ADR-0027"),
            "{}",
            found[0].message
        );
        assert!(found[0].message.contains(dir));
        // 没有 DDL、没有表引用的 report 代码与 llm 代码照常通过
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/llm/mod.rs",
                "pub fn complete(prompt: &str) -> usize { prompt.len() }"
            )]),
            Vec::<&str>::new()
        );
        // 引用别的模块的表则报 R1
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/report/store.rs",
                "const Q: &str = \"SELECT * FROM grf_entity\";"
            )]),
            vec!["R1"]
        );
    }

    #[test]
    fn arc_005_infra_db_test_fixtures_are_exempt_but_production_code_and_module_tests_are_not() {
        let fixture = "const A: &str = \"CREATE TABLE x_y (a TEXT, id INTEGER PRIMARY KEY)\";\nconst B: &str = \"DROP TRIGGER aud_event_no_update\";";
        // infra/db 的 #[cfg(test)] 模块、tests.rs、tests/ 下的文件：免检
        let in_test_module = format!(
            "pub fn f() {{}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    fn g() {{ if true {{ let _ = 1; }} }}\n    {fixture}\n}}"
        );
        assert_eq!(
            rules(&[("crates/clairmap-core/src/infra/db/sql.rs", &in_test_module)]),
            Vec::<&str>::new()
        );
        for path in [
            "crates/clairmap-core/src/infra/db/tests.rs",
            "crates/clairmap-core/src/infra/db/tests/guard.rs",
            "crates/clairmap-core/src/infra/db/sql_tests.rs",
        ] {
            assert_eq!(rules(&[(path, fixture)]), Vec::<&str>::new(), "{path}");
        }
        // 同样的内容写在 infra/db 的生产代码里不行
        let found = rules(&[("crates/clairmap-core/src/infra/db/sql.rs", fixture)]);
        assert!(
            found.contains(&"R1") && found.contains(&"R2") && found.contains(&"R5"),
            "{found:?}"
        );
        // 测试模块结束之后的代码恢复检查
        let after_test_module = format!(
            "#[cfg(test)]\nmod tests {{ {fixture} }}\nconst C: &str = \"CREATE TABLE z (a TEXT)\";"
        );
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/infra/db/sql.rs",
                &after_test_module
            )]),
            vec!["R2"]
        );
        // 业务模块的测试代码照常检查
        let module_test = format!("#[cfg(test)]\nmod tests {{ {fixture} }}");
        let module = rules(&[("crates/clairmap-core/src/modules/note/mod.rs", &module_test)]);
        assert!(
            module.contains(&"R1") && module.contains(&"R2"),
            "{module:?}"
        );
        assert!(!rules(&[("crates/clairmap-core/src/modules/note/tests.rs", fixture)]).is_empty());
    }

    #[test]
    fn arc_005_unregistered_module_directory_is_reported_once() {
        let found = violations(&[
            (
                "crates/clairmap-core/src/modules/stats/mod.rs",
                "pub fn f() {}",
            ),
            (
                "crates/clairmap-core/src/modules/stats/store.rs",
                "pub fn g() {}",
            ),
        ]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, "R1");
        assert!(found[0].message.contains("stats") && found[0].message.contains("ADR-0027"));
    }

    #[test]
    fn arc_005_rusqlite_only_in_infra_db() {
        // 允许的位置：只有 infra/db（含它的测试文件）
        for path in [
            "crates/clairmap-core/src/infra/db/mod.rs",
            "crates/clairmap-core/src/infra/db.rs",
            "crates/clairmap-core/src/infra/db/tests/open.rs",
        ] {
            assert_eq!(
                rules(&[(path, "use rusqlite::Connection;")]),
                Vec::<&str>::new(),
                "{path}"
            );
        }
        // 不允许的位置：业务模块的 store（目录、store.rs、store 下的测试）也不行（ADR-0028 第 8 条、storage.md）
        for path in [
            "crates/clairmap-core/src/modules/note/store/mod.rs",
            "crates/clairmap-core/src/modules/note/store/tests.rs",
            "crates/clairmap-core/src/modules/note/store.rs",
            "crates/clairmap-core/src/modules/project/store/mod.rs",
            "crates/clairmap-core/src/modules/note/mod.rs",
            "crates/clairmap-core/src/modules/note.rs",
            "crates/clairmap-core/src/modules/note/storefront.rs",
            "crates/clairmap-core/src/infra/hlc.rs",
            "crates/clairmap-core/src/infra/dbx/mod.rs",
            "crates/clairmap-core/src/commands/mod.rs",
            "crates/clairmap-core/tests/db.rs",
            "crates/clairmap-cli/src/main.rs",
        ] {
            let found = violations(&[(path, "use rusqlite::Connection;")]);
            assert_eq!(found.len(), 1, "{path}：{found:?}");
            assert_eq!(found[0].rule, "R3", "{path}");
            assert!(
                found[0].message.contains("infra/db"),
                "{}",
                found[0].message
            );
        }
        // 注释与字符串里提到 rusqlite 不算
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/mod.rs",
                "// 存储用 rusqlite，在 store 里\nconst M: &str = \"rusqlite 版本\";"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn arc_009_autoincrement_is_rejected_everywhere_in_core() {
        for (path, text) in [
            (
                "crates/clairmap-core/src/modules/ingest/migrations/project_0001.sql",
                "CREATE TABLE ing_batch (n INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT);",
            ),
            (
                "crates/clairmap-core/src/modules/ingest/store.rs",
                "const D: &str = \"CREATE TABLE ing_batch (id TEXT, n integer primary key autoincrement)\";",
            ),
        ] {
            let found = rules(&[(path, text)]);
            assert!(found.contains(&"R5"), "{path}：{found:?}");
        }
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/ingest/migrations/project_0001.sql",
                "-- AUTOINCREMENT 只在注释里\nCREATE TABLE ing_batch (id TEXT PRIMARY KEY);"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn arc_009_integer_primary_keys_are_limited_to_the_whitelist() {
        // 白名单：aud_event.seq 与 sch_block_map.rid
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/audit/migrations/global_0001.sql",
                "CREATE TABLE aud_event (seq INTEGER PRIMARY KEY, x TEXT) STRICT;"
            )]),
            Vec::<&str>::new()
        );
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/search/migrations/project_0001.sql",
                "CREATE TABLE sch_block_map (rid INTEGER PRIMARY KEY, block_id TEXT NOT NULL UNIQUE) STRICT;"
            )]),
            Vec::<&str>::new()
        );
        // 白名单按 (表, 列) 匹配：同名列在别的表里不行，白名单的表换了列也不行
        let found = violations(&[(
            "crates/clairmap-core/src/modules/ingest/migrations/project_0001.sql",
            "CREATE TABLE ing_x (rid INTEGER PRIMARY KEY);",
        )]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, "R5");
        assert!(
            found[0].message.contains("ing_x.rid"),
            "{}",
            found[0].message
        );
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/audit/migrations/global_0001.sql",
                "CREATE TABLE aud_event (id INTEGER PRIMARY KEY, seq INTEGER);"
            )]),
            vec!["R5"]
        );
        // 带 NOT NULL 的写法也是 rowid 别名
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/migrations/project_0001.sql",
                "CREATE TABLE nte_a (id INTEGER NOT NULL PRIMARY KEY, t TEXT);"
            )]),
            vec!["R5"]
        );
        // TEXT 主键、复合主键、普通整数列都没问题
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/migrations/project_0001.sql",
                "CREATE TABLE nte_a (id TEXT PRIMARY KEY, n INTEGER NOT NULL DEFAULT 0) STRICT;\nCREATE TABLE nte_b (a TEXT, b INTEGER, PRIMARY KEY (a, b)) STRICT;"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn arc_009_table_level_single_column_integer_primary_key_is_rejected() {
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/migrations/project_0001.sql",
                "CREATE TABLE nte_a (id INTEGER NOT NULL, t TEXT, PRIMARY KEY (id));"
            )]),
            vec!["R5"]
        );
        // 列是 TEXT 的表级主键没问题
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/migrations/project_0001.sql",
                "CREATE TABLE nte_a (id TEXT NOT NULL, n INTEGER, PRIMARY KEY (id));"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn log_003_transaction_control_is_confined_to_infra_db() {
        let store = "crates/clairmap-core/src/modules/note/store.rs";
        // 调用
        let found = violations(&[(
            store,
            "fn f(c: &mut Conn) { let t = c.transaction(); t.commit(); }",
        )]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, "R6");
        for call in [
            "c.unchecked_transaction()",
            "c.transaction_with_behavior(b)",
            "c . transaction ()",
            "c.savepoint()",
            "c.savepoint_with_name(n)",
            "Transaction::new(c, Behavior::Immediate)",
            "Transaction::new_unchecked(c, b)",
            "Savepoint::new(c)",
            "db::Savepoint :: with_name(c, n)",
        ] {
            assert_eq!(
                rules(&[(store, &format!("fn f() {{ {call}; }}"))]),
                vec!["R6"],
                "{call}"
            );
        }
        // SQL 文本
        for sql in [
            "BEGIN",
            "BEGIN IMMEDIATE",
            "COMMIT",
            "ROLLBACK",
            "ROLLBACK TO sp1",
            "SAVEPOINT sp1",
            "RELEASE sp1",
            "END TRANSACTION",
            "INSERT INTO nte_a VALUES (1); COMMIT",
        ] {
            assert_eq!(
                rules(&[(store, &format!("const S: &str = \"{sql}\";"))]),
                vec!["R6"],
                "{sql}"
            );
        }
        // END 是 COMMIT 的同义词：和别的语句写在一起，或在执行位置，才算；单独一个 "END" 字面量不算
        assert_eq!(
            rules(&[(
                store,
                "const S: &str = \"BEGIN; INSERT INTO nte_a VALUES (1); END\";"
            )]),
            vec!["R6", "R6"]
        );
        assert_eq!(
            rules(&[(store, "fn f(c: &C) { c.execute(\"end\", ()); }")]),
            vec!["R6"]
        );
        assert_eq!(
            rules(&[(store, "const MARK: &str = \"END\";")]),
            Vec::<&str>::new()
        );
        // 小写的也要在 execute 一类调用的参数位置才算
        assert_eq!(
            rules(&[(
                store,
                "fn f(c: &C) { c.execute_batch(\"begin immediate\"); }"
            )]),
            vec!["R6"]
        );
        // 业务代码真正用的 Tx / Query 方法同样是执行位置（XT-05）
        for method in [
            "query_row",
            "query_opt",
            "query_all",
            "query_i64",
            "query_text",
            "for_each",
            "execute",
        ] {
            for sql in ["begin immediate", "commit", "savepoint sp", "end"] {
                assert_eq!(
                    rules(&[(
                        store,
                        &format!("fn f(tx: &mut Tx) {{ tx.{method}(\"{sql}\", &[]); }}")
                    )]),
                    vec!["R6"],
                    "{method} {sql}"
                );
            }
        }
        assert_eq!(
            rules(&[(
                store,
                "fn f(c: &C) { c.execute(&format!(\"savepoint {name}\"), ()); }"
            )]),
            vec!["R6"]
        );
        // 迁移文件里的事务语句
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/migrations/project_0001.sql",
                "BEGIN;\nCREATE TABLE nte_a (id TEXT);\nCOMMIT;"
            )]),
            vec!["R6", "R6"]
        );
        // infra/db 里都可以
        assert_eq!(
            rules(&[(
                DB,
                "fn f(c: &mut C) { let t = c.transaction(); c.execute_batch(\"BEGIN IMMEDIATE\"); c.execute(\"COMMIT\", ()); }"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn log_003_trigger_bodies_and_enum_names_are_not_transaction_control() {
        let audit = "crates/clairmap-core/src/modules/audit/store.rs";
        // 触发器的 BEGIN … END、RAISE(ROLLBACK, …)
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/audit/migrations/global_0001.sql",
                "CREATE TRIGGER aud_event_a BEFORE UPDATE ON aud_event\nBEGIN\n  SELECT RAISE(ROLLBACK, 'COMMIT not allowed');\nEND;\nCREATE TRIGGER aud_event_b BEFORE DELETE ON aud_event\nBEGIN SELECT RAISE(ABORT, 'x'); END;"
            )]),
            Vec::<&str>::new()
        );
        assert_eq!(
            rules(&[(
                audit,
                "const T: &str = \"CREATE TRIGGER aud_event_a BEFORE UPDATE ON aud_event\\nBEGIN SELECT RAISE(ABORT, 'x'); END;\";"
            )]),
            Vec::<&str>::new()
        );
        // 审计的 phase 取值、普通英文
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/audit/mod.rs",
                "fn phase(done: bool) -> &'static str { if done { \"done\" } else { \"begin\" } }\nconst M: &str = \"commit failed\";\nconst R: &str = \"release notes\";"
            )]),
            Vec::<&str>::new()
        );
        // 注释里提到
        assert_eq!(
            rules(&[(
                audit,
                "// 事务用 .transaction( 开启，COMMIT 在 infra/db\nfn f() {}"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn log_003_auditor_impls_only_in_the_audit_module() {
        // 允许：modules/audit 里（单文件与目录两种形态，含它的测试代码与测试用实现）
        for path in [
            "crates/clairmap-core/src/modules/audit.rs",
            "crates/clairmap-core/src/modules/audit/mod.rs",
            "crates/clairmap-core/src/modules/audit/test_support.rs",
            "crates/clairmap-core/src/modules/audit/tests/chain.rs",
        ] {
            assert_eq!(
                rules(&[(path, "struct SqlAuditor;\nimpl Auditor for SqlAuditor {}")]),
                Vec::<&str>::new(),
                "{path}"
            );
        }
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/audit/mod.rs",
                "#[cfg(test)]\nmod tests {\n    struct Flaky;\n    impl Auditor for Flaky {}\n}"
            )]),
            Vec::<&str>::new()
        );
        // 不允许：别处，各种写法
        for text in [
            "impl Auditor for Quiet {}",
            "impl crate::modules::audit::Auditor for Quiet {}",
            "impl ::clairmap_core::infra::db::Auditor for Quiet {}",
            "impl<T: Send> Auditor for Wrapper<T> {}",
            "impl<'a, T: Into<String>> infra::db::Auditor for Wrapper<'a, T> {}",
            "impl\n    Auditor\n    for Quiet {}",
            "impl Auditor<Tx> for Quiet {}",
            "impl<T> Auditor for T {}",
            "macro_rules! quiet { ($t:ty) => { impl $crate::infra::db::Auditor for $t {} } }",
        ] {
            for path in [
                "crates/clairmap-core/src/modules/note/mod.rs",
                DB,
                "crates/clairmap-cli/src/main.rs",
                "crates/clairmap-core/src/commands/mod.rs",
            ] {
                let found = rules(&[(path, text)]);
                assert!(found.contains(&"R7"), "{path}：{text:?}：{found:?}");
            }
        }
        // 泛型约束里的 Auditor、使用 Auditor 都不是实现
        assert_eq!(
            rules(&[(
                DB,
                "pub struct Db<A: Auditor> { a: A }\nimpl<A: Auditor> Db<A> { fn new(a: A) -> Self { Self { a } } }\nimpl<A: Auditor> Clone for Db<A> {}"
            )]),
            Vec::<&str>::new()
        );
        // 注释与字符串里的不算
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/mod.rs",
                "// impl Auditor for X 只能写在 audit\nconst S: &str = \"impl Auditor for X\";"
            )]),
            Vec::<&str>::new()
        );
    }

    /// XT-04：ADR-0028 与 storage.md 没有“测试代码例外”，测试用实现也只能放在 modules/audit。
    #[test]
    fn log_003_auditor_impls_in_test_code_outside_the_audit_module_are_rejected() {
        let double = "struct Failing;\nimpl Auditor for Failing {}";
        let inline = format!("pub fn f() {{}}\n#[cfg(test)]\nmod tests {{\n    {double}\n}}");
        for (path, text) in [
            (DB, inline.as_str()),
            ("crates/clairmap-core/src/infra/db/tests.rs", double),
            ("crates/clairmap-core/src/infra/db/engine_tests.rs", double),
            ("crates/clairmap-core/src/infra/db/tests/guard.rs", double),
            ("crates/clairmap-core/src/modules/project/tests.rs", double),
            // 不带 #[cfg(test)] 的 `mod support_tests;`：只看文件名的旧写法放过它
            (
                "crates/clairmap-core/src/modules/project/support_tests.rs",
                double,
            ),
            ("crates/clairmap-core/tests/audit.rs", double),
            // `#[cfg(test)]` 加在 impl 上，不是模块块
            (DB, "#[cfg(test)]\nimpl Auditor for Quiet {}"),
        ] {
            let found = rules(&[(path, text)]);
            assert!(found.contains(&"R7"), "{path}：{text:?}：{found:?}");
        }
        assert_eq!(
            rules(&[
                (
                    "crates/clairmap-core/src/modules/project/mod.rs",
                    "mod tests;\npub fn f() {}"
                ),
                (
                    "crates/clairmap-core/src/modules/project/tests.rs",
                    "struct Quiet;\nimpl Auditor for Quiet {}"
                ),
            ]),
            vec!["R7"]
        );
    }

    /// XT-04：`use … as` 的别名、跨文件的别名、宏里的 `$crate` 路径都认得。
    #[test]
    fn log_003_auditor_aliases_are_followed() {
        let note = "crates/clairmap-core/src/modules/note/mod.rs";
        for text in [
            "use crate::infra::db::Auditor as Sink;\nstruct Quiet;\nimpl Sink for Quiet {}",
            "use crate::infra::db::{Auditor as Sink, Tx};\nimpl Sink for Quiet {}",
            "use crate::infra::db::Auditor as Sink;\nimpl crate::x::Sink for Quiet {}",
            "use crate::infra::db::Auditor as Sink;\nimpl<T> Sink<T> for Quiet {}",
        ] {
            assert!(rules(&[(note, text)]).contains(&"R7"), "{text:?}");
        }
        // 别名在一个文件里起，在另一个文件里实现
        let found = rules(&[
            (
                "crates/clairmap-core/src/infra/db/mod.rs",
                "pub use self::audit_api::Auditor as Sink;",
            ),
            (
                "crates/clairmap-core/src/modules/note/mod.rs",
                "impl Sink for Quiet {}",
            ),
        ]);
        assert!(found.contains(&"R7"), "{found:?}");
        // `as _` 不是可用的名字；别的 trait 取同名别名也不会误报
        assert_eq!(
            rules(&[(
                note,
                "use crate::infra::db::Auditor as _;\nuse std::fmt::Display as Sink;\nimpl std::fmt::Display for Quiet {}"
            )]),
            Vec::<&str>::new()
        );
        assert_eq!(
            rules(&[(
                note,
                "use std::fmt::Display as Sink;\nimpl Sink for Quiet {}"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn log_003_auditor_types_are_defined_only_in_the_audit_module() {
        // modules/audit 之外不得定义以 Auditor 结尾的类型，不论叫什么
        for name in [
            "SilentAuditor",
            "DiscardAuditor",
            "FakeAuditor",
            "MockAuditor",
            "CountingAuditor",
            "SqlAuditor",
        ] {
            for definition in ["struct", "enum", "union", "type"] {
                let text = if definition == "type" {
                    format!("{definition} {name} = u8;")
                } else {
                    format!("{definition} {name} {{}}")
                };
                for path in [
                    "crates/clairmap-core/src/modules/note/mod.rs",
                    "crates/clairmap-core/src/infra/db/tests/guard.rs",
                    "crates/clairmap-cli/src/main.rs",
                ] {
                    let found = violations(&[(path, &text)]);
                    assert!(
                        found
                            .iter()
                            .any(|v| v.rule == "R7" && v.message.contains(name)),
                        "{path}：{text}：{found:?}"
                    );
                }
                // modules/audit 里可以定义；只有空实现式的命名仍然被报
                let noop_style = [
                    "SilentAuditor",
                    "DiscardAuditor",
                    "FakeAuditor",
                    "MockAuditor",
                ]
                .contains(&name);
                let in_audit = rules(&[(
                    "crates/clairmap-core/src/modules/audit/test_support.rs",
                    &text,
                )]);
                assert_eq!(
                    in_audit.contains(&"R7"),
                    noop_style,
                    "{name}：{text}：{in_audit:?}"
                );
            }
        }
        // infra/db 里的 trait Auditor 本身是被实现的那个 trait
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/infra/db/audit_api.rs",
                "pub(crate) trait Auditor: Send + Sync {}"
            )]),
            Vec::<&str>::new()
        );
        // 别处的同名 trait、名字不以 Auditor 结尾的类型都不算
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/mod.rs",
                "trait Auditor {}"
            )]),
            vec!["R7"]
        );
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/mod.rs",
                "struct AuditorError;\nenum AuditorKind {}\nstruct Quiet;"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn log_003_noop_style_auditor_names_are_rejected_everywhere() {
        for name in [
            "NoopAuditor",
            "NullAuditor",
            "DisabledAuditor",
            "SkipAuditor",
            "NopAuditor",
            "BypassAuditor",
            "noop_auditor",
            "NULL_AUDITOR",
            "AuditorNoop",
            "auditor_disabled",
            "make_dummy_auditor",
            "SilentAuditor",
            "DiscardAuditor",
            "FakeAuditor",
            "MockAuditor",
            "StubAuditor",
            "NoAuditor",
            // 不叫 Auditor 的“关闭审计”命名同样不行
            "NoAudit",
            "NoopAudit",
            "skip_audit",
            "DisableAudit",
            "audit_disabled",
        ] {
            // 测试代码、modules/audit 里也不行
            for (path, text) in [
                (
                    "crates/clairmap-core/src/infra/db/mod.rs",
                    format!("struct {name};"),
                ),
                (
                    "crates/clairmap-core/src/modules/audit/mod.rs",
                    format!("#[cfg(test)]\nmod tests {{ fn f() {{ let _ = {name}; }} }}"),
                ),
                (
                    "crates/clairmap-cli/src/main.rs",
                    format!("fn {name}() {{}}"),
                ),
            ] {
                let found = violations(&[(path, &text)]);
                assert!(
                    found
                        .iter()
                        .any(|v| v.rule == "R7" && v.message.contains(name)),
                    "{path}：{name}：{found:?}"
                );
            }
        }
        // 正常命名
        for name in [
            "SqlAuditor",
            "FailingAuditor",
            "RecordingAuditor",
            "Auditor",
            "auditor",
            "AuditorError",
            "NullableThing",
            "SkipList",
            "AuditEvent",
            "AuditAction",
            "audit_event",
            "AuditDetail",
            "unaudited",
            "audit_failure_during_migration_leaves_no_trace",
            "ignored_events_are_still_audited_by_the_auditor",
        ] {
            assert_eq!(
                rules(&[(
                    "crates/clairmap-core/src/modules/audit/mod.rs",
                    &format!("struct {name};")
                )]),
                Vec::<&str>::new(),
                "{name}"
            );
        }
        assert_eq!(identifier_words("NoopAuditor"), ["noop", "auditor"]);
        assert_eq!(identifier_words("NOOP_AUDITOR"), ["noop", "auditor"]);
        assert_eq!(
            identifier_words("make_dummy_auditor"),
            ["make", "dummy", "auditor"]
        );
        assert_eq!(identifier_words("HTTPAuditor"), ["http", "auditor"]);
    }

    #[test]
    fn log_003_config_contract_has_no_audit_switch() {
        let clean = "/// 审计不可关闭，所以这里没有对应的开关。\n#[derive(Debug)]\npub struct Config {\n    pub data_dir: Option<String>,\n    // audit 只在注释里\n}\nconst S: &str = \"http://example.invalid\";";
        assert_eq!(rules(&[(CONFIG_CONTRACT, clean)]), Vec::<&str>::new());
        for dirty in [
            "pub struct Config { pub audit: bool }",
            "pub struct Config { pub disable_audit: bool }",
            "pub struct Config { pub audit_enabled: bool }",
            "pub struct AuditConfig { pub level: u8 }",
            "pub struct Config { #[serde(rename = \"audit\")] pub a: bool }",
            "pub struct Config { #[serde(alias = \"skip-audit\")] pub a: bool }",
        ] {
            let found = violations(&[(CONFIG_CONTRACT, dirty)]);
            assert!(found.iter().any(|v| v.rule == "R8"), "{dirty}：{found:?}");
        }
        // 其他文件里的 audit 不受这条约束（审计契约本来就叫 audit）
        assert_eq!(
            rules(&[(
                "crates/clairmap-contracts/src/audit.rs",
                "pub struct AuditEvent { pub audit_id: String }"
            )]),
            Vec::<&str>::new()
        );
    }

    /// XT-14：换个名字（journal、trail）绕不过去；配置命令的契约、核心的配置键注册表也要扫。
    #[test]
    fn log_003_audit_switch_scan_covers_synonyms_and_every_config_file() {
        for dirty in [
            "pub struct LogConfig { pub journal: bool }",
            "pub struct LogConfig { pub trail_enabled: bool }",
            "pub struct LogConfig { pub EventJournal: bool }",
            "pub struct LogConfig { #[serde(rename = \"event-trail\")] pub a: bool }",
        ] {
            let found = violations(&[(CONFIG_CONTRACT, dirty)]);
            assert!(found.iter().any(|v| v.rule == "R8"), "{dirty}：{found:?}");
        }
        for path in [
            "crates/clairmap-contracts/src/config_cmd.rs",
            "crates/clairmap-core/src/config.rs",
            "crates/clairmap-core/src/config/keys.rs",
        ] {
            let found = violations(&[(path, "pub struct ConfigSetArgs { pub audit_off: bool }")]);
            assert!(found.iter().any(|v| v.rule == "R8"), "{path}：{found:?}");
        }
        // 命令实现本来就要调用审计接口：commands/config.rs 不在扫描范围内
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/commands/config.rs",
                "use clairmap_contracts::audit::AuditAction;
fn f() -> AuditAction { AuditAction::ConfigChange }"
            )]),
            Vec::<&str>::new()
        );
        // 词是按单词拆的：trailing、journalism 这类词不是 trail、journal
        assert_eq!(
            rules(&[(
                CONFIG_CONTRACT,
                "pub struct C { pub trailing_newline: bool, pub trails: u8 }"
            )]),
            Vec::<&str>::new()
        );
        // 测试代码免检：配置文件自己的测试模块可以写“`audit` 键必须被拒绝”的反向测试
        let with_test = "pub struct Config { pub data_dir: Option<String> }
#[cfg(test)]
mod tests {
    #[test]
    fn audit_key_is_rejected() { let key = \"audit.enabled\"; let _ = key; }
}";
        assert_eq!(rules(&[(CONFIG_CONTRACT, with_test)]), Vec::<&str>::new());
        assert_eq!(
            rules(&[(
                "crates/clairmap-contracts/src/config_tests.rs",
                "fn audit_key_is_rejected() { let _ = \"audit.enabled\"; }"
            )]),
            Vec::<&str>::new()
        );
        // 测试模块之后的生产代码照常检查，行号指向字符串所在行
        let after_test = "#[cfg(test)]
mod tests { fn t() {} }
pub struct Config {
    #[serde(rename = \"audit\")]
    pub a: bool,
}";
        let found = violations(&[(CONFIG_CONTRACT, after_test)]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].rule, found[0].line), ("R8", 4));
    }

    /// XT-03：store 也没有 rusqlite 可用，自然开不出未经审计的连接或自己控制事务。
    #[test]
    fn arc_005_module_store_cannot_open_connections_or_control_transactions() {
        let found = violations(&[(
            PROJECT_STORE,
            "use rusqlite::Connection;\nfn f(c: &mut Connection) {\n    let _ = c.savepoint();\n    let _ = Transaction::new(c, Behavior::Immediate);\n    let _ = Connection::open(\"x.db\");\n}",
        )]);
        let rules: Vec<&str> = found.iter().map(|v| v.rule).collect();
        assert_eq!(rules, ["R3", "R6", "R6"], "{found:?}");
        assert_eq!(
            found.iter().map(|v| v.line).collect::<Vec<_>>(),
            [1, 3, 4],
            "{found:?}"
        );
    }

    /// XT-05：常量里的 SQL、不常见的语句、单引号标识符、整串表名常量。
    #[test]
    fn arc_005_less_common_sql_spellings_are_still_cross_module_references() {
        for sql in [
            "REPLACE INTO aud_event (seq) VALUES (1)",
            "replace into aud_event (seq) values (1)",
            "ANALYZE aud_event",
            "SELECT * FROM 'aud_event'",
            "select * from\n  'aud_event' where 1",
            "SELECT * FROM \\\"aud_event\\\"",
            "SELECT * FROM [aud_event]",
            "SELECT * FROM `aud_event`",
            "UPDATE 'aud_event' SET a = 1",
            "WITH x AS (SELECT * FROM aud_event) SELECT * FROM x",
        ] {
            assert_eq!(
                rules(&[(PROJECT_STORE, &format!("const Q: &str = \"{sql}\";"))]),
                vec!["R1"],
                "{sql}"
            );
        }
        // 执行位置的字面量：Tx 与 Query 的方法
        for method in [
            "query_row",
            "query_opt",
            "query_all",
            "query_i64",
            "query_text",
            "for_each",
            "execute",
        ] {
            assert_eq!(
                rules(&[(
                    PROJECT_STORE,
                    &format!("fn f(tx: &mut Tx) {{ tx.{method}(\"x aud_event\", &[]); }}")
                )]),
                vec!["R1"],
                "{method}"
            );
        }
        // 取值位置的单引号照旧不算引用
        assert_eq!(
            rules(&[(
                PROJECT_STORE,
                "const Q: &str = \"SELECT * FROM prj_a WHERE kind = 'aud_event'\";"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn arc_005_table_name_constants_of_other_modules_are_references() {
        let audit_ddl = (
            "crates/clairmap-core/src/modules/audit/migrations/global_0001.sql",
            "CREATE TABLE aud_event (seq INTEGER PRIMARY KEY, x TEXT) STRICT;",
        );
        // 表名存成常量再拼进 SQL
        let found = violations(&[
            audit_ddl,
            (
                PROJECT_STORE,
                "const T: &str = \"aud_event\";\nfn q() -> String { format!(\"DELETE FROM {T}\") }",
            ),
        ]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].rule, found[0].line), ("R1", 1));
        assert!(found[0].message.contains("aud_event") && found[0].message.contains("audit"));
        // concat! 拆开的写法
        assert_eq!(
            rules(&[
                audit_ddl,
                (
                    PROJECT_STORE,
                    "const Q: &str = concat!(\"SELECT * FROM \", \"aud_event\");"
                ),
            ]),
            vec!["R1"]
        );
        // 自己的表、没有登记的名字、列名、infra 里的表名清单都不算
        assert_eq!(
            rules(&[
                audit_ddl,
                (
                    "crates/clairmap-core/src/modules/audit/mod.rs",
                    "const T: &str = \"aud_event\";"
                ),
                (
                    PROJECT_STORE,
                    "const A: &str = \"aud_unknown\";\nconst B: &str = \"job_id\";"
                ),
                (
                    "crates/clairmap-core/src/infra/db/registry.rs",
                    "const W: &str = \"aud_event\";"
                ),
            ]),
            Vec::<&str>::new()
        );
        // 带说明文字的字符串不是表名
        assert_eq!(
            rules(&[
                audit_ddl,
                (PROJECT_STORE, "const M: &str = \"表 aud_event 不存在\";")
            ]),
            Vec::<&str>::new()
        );
    }

    /// XT-06：整数主键的各种写法。
    #[test]
    fn arc_009_integer_primary_key_spellings_are_all_caught() {
        let note = |sql: &str| {
            rules(&[(
                "crates/clairmap-core/src/modules/note/migrations/project_0001.sql",
                sql,
            )])
        };
        for ddl in [
            "CREATE TABLE nte_a (id INTEGER NOT NULL DEFAULT 0 PRIMARY KEY);",
            "CREATE TABLE nte_a (id INTEGER CONSTRAINT pk PRIMARY KEY);",
            "CREATE TABLE nte_a (\"id\" INTEGER PRIMARY KEY);",
            "CREATE TABLE nte_a (`id` INTEGER PRIMARY KEY, t TEXT);",
            "CREATE TABLE nte_a ([id] integer primary key);",
            "CREATE TABLE nte_a (t TEXT, id INTEGER NOT NULL, CONSTRAINT pk PRIMARY KEY (id));",
            "CREATE TABLE nte_a (id INTEGER, PRIMARY KEY (\"id\" DESC));",
            "CREATE TABLE IF NOT EXISTS \"nte_a\" (id INTEGER PRIMARY KEY) STRICT;",
            "CREATE TABLE nte_a (t TEXT CHECK (t IN ('a', 'b')), id INTEGER PRIMARY KEY);",
        ] {
            assert_eq!(note(ddl), vec!["R5"], "{ddl}");
        }
        for ddl in [
            "CREATE TABLE nte_a (id TEXT PRIMARY KEY, n INTEGER NOT NULL DEFAULT 0);",
            "CREATE TABLE nte_a (a INTEGER, b INTEGER, PRIMARY KEY (a, b));",
            "CREATE TABLE nte_a (id TEXT, n INTEGER, PRIMARY KEY (id));",
            "CREATE TABLE nte_a (id TEXT PRIMARY KEY, n INTEGER REFERENCES nte_b(id));",
            "CREATE TABLE nte_a (n INTEGER DEFAULT (1), id TEXT PRIMARY KEY);",
            "CREATE TABLE nte_a AS SELECT 1;",
        ] {
            assert_eq!(note(ddl), Vec::<&str>::new(), "{ddl}");
        }
        // 违规的行号指向列所在的行
        let found = violations(&[(
            "crates/clairmap-core/src/modules/note/migrations/project_0001.sql",
            "CREATE TABLE nte_a (\n  t TEXT,\n  id INTEGER PRIMARY KEY\n);",
        )]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].rule, found[0].line), ("R5", 3));
        assert!(
            found[0].message.contains("nte_a.id"),
            "{}",
            found[0].message
        );
    }

    /// XT-06：DDL 名称的各种写法与 `ALTER TABLE … RENAME TO`。
    #[test]
    fn arc_005_ddl_name_spellings_and_renames_are_checked() {
        let note = |sql: &str| {
            rules(&[(
                "crates/clairmap-core/src/modules/note/migrations/project_0001.sql",
                sql,
            )])
        };
        // 触发器可以省略 BEFORE / AFTER
        assert_eq!(
            note("CREATE TRIGGER evil DELETE ON nte_a BEGIN SELECT 1; END;"),
            vec!["R2"]
        );
        assert_eq!(
            note("CREATE TRIGGER nte_ok UPDATE ON nte_a BEGIN SELECT 1; END;"),
            Vec::<&str>::new()
        );
        // 带空格与单引号的名称
        for ddl in [
            "CREATE TABLE \"plain name\" (id TEXT);",
            "CREATE TABLE \"nte a\" (id TEXT);",
            "CREATE TABLE 'plain' (id TEXT);",
            "CREATE INDEX [plain] ON nte_a (id);",
            "CREATE VIEW `plain view` AS SELECT 1;",
        ] {
            assert_eq!(note(ddl), vec!["R2"], "{ddl}");
        }
        assert_eq!(
            note("CREATE TABLE `nte_x` (id TEXT);\nCREATE TABLE \"nte_y\" (id TEXT);"),
            Vec::<&str>::new()
        );
        // 改名：新名字也要带前缀
        assert_eq!(note("ALTER TABLE nte_a RENAME TO plain_name;"), vec!["R2"]);
        assert_eq!(
            note("ALTER TABLE nte_a RENAME TO \"plain name\";"),
            vec!["R2"]
        );
        assert_eq!(
            note("ALTER TABLE nte_a RENAME TO nte_b;"),
            Vec::<&str>::new()
        );
        assert_eq!(
            note("ALTER TABLE nte_a RENAME COLUMN a TO b;"),
            Vec::<&str>::new()
        );
        // DELETE、INSERT、UPDATE 只对触发器算 DDL 之后的词：英文句子不是 DDL
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/mod.rs",
                "const E: &str = \"create table x delete rows, create view y update later\";"
            )]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn log_003_a_bare_end_closes_only_its_own_trigger() {
        let audit = "crates/clairmap-core/src/modules/audit/migrations/global_0001.sql";
        // 触发器自己的 END 不算，多出来的 END 是事务提交
        assert_eq!(
            rules(&[(
                audit,
                "CREATE TRIGGER aud_event_a BEFORE UPDATE ON aud_event BEGIN SELECT RAISE(ABORT, 'x'); END;"
            )]),
            Vec::<&str>::new()
        );
        assert_eq!(
            rules(&[(
                audit,
                "CREATE TRIGGER aud_event_a BEFORE UPDATE ON aud_event BEGIN SELECT 1; SELECT 2; END;\nEND;"
            )]),
            vec!["R6"]
        );
        // 触发器体里用 CASE … END 表达式
        assert_eq!(
            rules(&[(
                audit,
                "CREATE TRIGGER aud_event_a BEFORE UPDATE ON aud_event BEGIN SELECT CASE WHEN 1 THEN RAISE(ABORT, 'x') END; END;"
            )]),
            Vec::<&str>::new()
        );
    }

    /// XT-09：`xtask-allow(R1): 理由` 是 R1 的逃生口。
    #[test]
    fn arc_005_xtask_allow_exempts_r1_only_and_only_with_a_reason() {
        let q = "const Q: &str = \"SELECT job_id FROM prj_x\";";
        let with =
            |before: &str, after: &str| rules(&[(PROJECT_STORE, &format!("{before}{q}{after}"))]);
        // 没有标记：列名 job_id 被当成 infra 的表，提示里说明了逃生口
        let found = violations(&[(PROJECT_STORE, q)]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, "R1");
        assert!(
            found[0].message.contains("列名") && found[0].message.contains("xtask-allow(R1)"),
            "{}",
            found[0].message
        );
        // 同一行、上一行
        assert_eq!(
            with(
                "",
                " // xtask-allow(R1): job_id 是任务引用列，不是 infra 的表"
            ),
            Vec::<&str>::new()
        );
        assert_eq!(
            with("// xtask-allow(R1): job_id 是任务引用列\n", ""),
            Vec::<&str>::new()
        );
        assert_eq!(
            with("/* xtask-allow(R1): 任务引用列 */\n", ""),
            Vec::<&str>::new()
        );
        // 隔了一行就不算
        assert_eq!(
            with("// xtask-allow(R1): job_id 是任务引用列\n\n", ""),
            vec!["R1"]
        );
        // 缺理由：不豁免，并且标记本身报 R0
        for bad in [
            "// xtask-allow(R1)\n",
            "// xtask-allow(R1):\n",
            "// xtask-allow(R1):   \n",
            "// xtask-allow(R1): ...\n",
        ] {
            assert_eq!(with(bad, ""), vec!["R0", "R1"], "{bad:?}");
        }
        // 豁免别的规则不行：R3、R6、R7 等是红线
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/note/mod.rs",
                "// xtask-allow(R3): 想用 rusqlite\nuse rusqlite::Connection;"
            )]),
            vec!["R0", "R3"]
        );
        // 不在注释里的不算
        assert_eq!(
            rules(&[(
                PROJECT_STORE,
                &format!("const M: &str = \"xtask-allow(R1): 理由\";\n{q}")
            )]),
            vec!["R1"]
        );
        // SQL 文件用 `--` 注释
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/project/migrations/project_0001.sql",
                "-- xtask-allow(R1): 任务引用\nCREATE TABLE prj_x (a TEXT REFERENCES job_task(id));"
            )]),
            Vec::<&str>::new()
        );
        // 跨多行的字面量：标记写在字面量的上一行即可
        assert_eq!(
            with("// xtask-allow(R1): 任务引用列\n", ""),
            Vec::<&str>::new()
        );
        assert_eq!(
            rules(&[(
                PROJECT_STORE,
                "// xtask-allow(R1): 任务引用列\nconst Q: &str = \"SELECT a,\n  job_id\n  FROM prj_x\";"
            )]),
            Vec::<&str>::new()
        );
        // 标记只豁免它所在的字面量，别处的违规照报
        assert_eq!(
            rules(&[(
                PROJECT_STORE,
                "// xtask-allow(R1): 任务引用列\nconst Q: &str = \"SELECT job_id FROM prj_x\";\n\nconst R: &str = \"SELECT * FROM aud_event\";"
            )]),
            vec!["R1"]
        );
    }

    /// XT-09：含 SELECT、UPDATE 等英文词的提示文案被当成 SQL 的误报，同样可以用标记豁免。
    #[test]
    fn arc_005_prose_that_looks_like_sql_can_be_exempted() {
        let found = violations(&[(
            "crates/clairmap-core/src/modules/project/mod.rs",
            "const M: &str = \"cannot update job_queue settings\";",
        )]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, "R1");
        assert_eq!(
            rules(&[(
                "crates/clairmap-core/src/modules/project/mod.rs",
                "// xtask-allow(R1): 提示文案，不是 SQL\nconst M: &str = \"cannot update job_queue settings\";"
            )]),
            Vec::<&str>::new()
        );
    }

    /// XT-13：违规行号按源码行算，`\n` 转义不算换行，续行反斜杠吃掉的换行要补回来。
    #[test]
    fn arc_005_violation_lines_follow_the_source_not_decoded_newlines() {
        let line_of = |path: &str, text: &str| {
            let found = violations(&[(path, text)]);
            assert_eq!(found.len(), 1, "{found:?}");
            found[0].line
        };
        // 整段 SQL 在同一行，用 \n 转义分隔
        assert_eq!(
            line_of(
                PROJECT_STORE,
                "const Q: &str = \"SELECT 1;\\nSELECT 2;\\nSELECT * FROM aud_event\";"
            ),
            1
        );
        // 续行反斜杠
        assert_eq!(
            line_of(
                PROJECT_STORE,
                "const Q: &str = \"SELECT 1;\\\n    SELECT * FROM aud_event\";\n"
            ),
            2
        );
        // 真换行
        assert_eq!(
            line_of(
                PROJECT_STORE,
                "fn f() {}\nconst Q: &str = \"SELECT 1;\nSELECT 2;\nSELECT * FROM aud_event\";"
            ),
            4
        );
        // 原始字符串与 \n 转义混用
        assert_eq!(
            line_of(
                PROJECT_STORE,
                "const Q: &str = r#\"SELECT 1;\nSELECT 2;\\nSELECT * FROM aud_event\"#;"
            ),
            2
        );
        // `.sql` 文件逐行一致
        assert_eq!(
            line_of(
                "crates/clairmap-core/src/modules/project/migrations/project_0001.sql",
                "CREATE TABLE prj_a (id TEXT);\n\nCREATE INDEX prj_a_i ON aud_event(x);"
            ),
            3
        );
        // 多字节字符在字面量里也不影响行号
        assert_eq!(
            line_of(
                PROJECT_STORE,
                "const Q: &str = \"-- 注释：项目\\nSELECT * FROM aud_event\";"
            ),
            1
        );
    }

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_root() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "clairmap-xtask-storage-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ))
    }

    fn write(root: &std::path::Path, relative: &str, text: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
        std::fs::write(path, text).expect("写文件");
    }

    #[test]
    fn arc_005_workspace_scan_reads_rust_and_sql_files_and_formats_errors() {
        let root = temp_root();
        let _ = std::fs::remove_dir_all(&root);
        write(
            &root,
            CONFIG_CONTRACT,
            "pub struct Config { pub data_dir: Option<String> }",
        );
        write(
            &root,
            "crates/clairmap-core/src/modules/note/migrations/project_0001.sql",
            "CREATE TABLE notes (id TEXT);",
        );
        write(
            &root,
            "crates/clairmap-core/src/modules/note/mod.rs",
            "use rusqlite::Connection;\n",
        );
        // 核心在场，R12 要求转码模块文件还在（见 `arc_005_r12_missing_text_or_source_file_…`）
        write(
            &root,
            "crates/clairmap-core/src/text.rs",
            "pub fn decode() {}",
        );
        write(
            &root,
            "crates/clairmap-core/target/ignored.rs",
            "use rusqlite::X;",
        );

        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 2, "{errors:#?}");
        assert!(
            errors.iter().any(|e| e.starts_with(
                "crates/clairmap-core/src/modules/note/migrations/project_0001.sql:1 [R2]"
            )),
            "{errors:#?}"
        );
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with("crates/clairmap-core/src/modules/note/mod.rs:1 [R3]")),
            "{errors:#?}"
        );
    }

    #[test]
    fn log_003_missing_config_contract_is_reported() {
        let root = temp_root();
        let _ = std::fs::remove_dir_all(&root);
        write(&root, "crates/clairmap-core/src/lib.rs", "pub fn f() {}");
        write(
            &root,
            "crates/clairmap-core/src/text.rs",
            "pub fn decode() {}",
        );

        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert!(errors[0].contains("config.rs") && errors[0].contains("LOG-003"));
    }

    #[test]
    fn arc_005_missing_core_source_directory_is_reported() {
        let root = temp_root();
        let _ = std::fs::remove_dir_all(&root);
        write(
            &root,
            CONFIG_CONTRACT,
            "pub struct Config { pub data_dir: Option<String> }",
        );

        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert!(errors[0].contains("CORE_SRC") && errors[0].contains("ARC-005"));
    }

    /// R8 只看源码里的名字；这条测试看行为：配置契约真的拒绝审计开关，生成的 Schema 里也没有。
    #[test]
    fn log_003_the_config_contract_rejects_audit_switches_and_its_schemas_have_none() {
        use clairmap_contracts::config::Config;

        for text in [
            r#"{ "audit": { "enabled": false } }"#,
            r#"{ "audit": false }"#,
            r#"{ "log": { "audit": false } }"#,
            r#"{ "log": { "audit_enabled": false } }"#,
            r#"{ "display": { "audit": true } }"#,
            r#"{ "sandbox": { "audit": "off" } }"#,
            r#"{ "journal": false }"#,
            r#"{ "trail": false }"#,
        ] {
            assert!(
                serde_json::from_str::<Config>(text).is_err(),
                "配置契约不应接受：{text}"
            );
        }
        // 默认配置序列化出来的键里没有审计字样
        let defaults = serde_json::to_string(&Config::default())
            .expect("序列化")
            .to_ascii_lowercase();
        for word in ["audit", "journal", "trail"] {
            assert!(!defaults.contains(word), "{word}：{defaults}");
        }
        // 入库的配置相关 Schema（配置本身与 config 命令的参数、输出）里没有审计开关
        let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 位于工作区根目录下")
            .join("schemas");
        let mut checked = 0;
        for entry in std::fs::read_dir(&schemas).expect("schemas 目录") {
            let path = entry.expect("目录项").path();
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if !(name.starts_with("config.") || name.starts_with("cli.config-")) {
                continue;
            }
            let text = std::fs::read_to_string(&path)
                .expect("读 Schema")
                .to_ascii_lowercase();
            for word in ["audit", "journal", "trail"] {
                assert!(!text.contains(word), "{name} 含 {word}");
            }
            checked += 1;
        }
        assert!(
            checked >= 2,
            "应至少检查 config 与 config 命令的 Schema，实际 {checked}"
        );
    }
}

/// R11、R12 的正反例（ADR-0032）：方法调用形式、别名、分组导入、测试代码豁免、没有逃生口。
#[cfg(test)]
mod source_boundary_tests {
    use super::{
        ENCODING_FILE, SOURCE_ACCESS_FILE, SourceFile, Violation, WORKER_ENCODING_FILE,
        check_files, check_workspace,
    };

    const INGEST: &str = "crates/clairmap-core/src/modules/ingest/walk.rs";
    const NOTE: &str = "crates/clairmap-core/src/modules/note/add.rs";

    fn check(path: &str, text: &str) -> Vec<Violation> {
        check_files(&[SourceFile {
            path: path.to_string(),
            text: text.to_string(),
        }])
    }

    fn rule_lines(path: &str, text: &str, rule: &str) -> Vec<usize> {
        check(path, text)
            .into_iter()
            .filter(|violation| violation.rule == rule)
            .map(|violation| violation.line)
            .collect()
    }

    fn flagged(path: &str, text: &str, rule: &str) -> bool {
        !rule_lines(path, text, rule).is_empty()
    }

    /// 在 `use` 与代码两种写法下，下列直接访问文件系统的写法都要被 R11 拦住。
    #[test]
    fn arc_005_r11_ingest_and_note_code_cannot_touch_the_filesystem_directly() {
        for path in [
            INGEST,
            NOTE,
            "crates/clairmap-core/src/modules/ingest/store/items.rs",
        ] {
            for dirty in [
                // std::fs：路径、分组导入、嵌套分组、别名
                "use std::fs;",
                "use std::fs::File;",
                "use std::fs::{self, File};",
                "use std::{fs, io};",
                "use std::{io::{self, Read}, fs::File};",
                "use ::std::fs as filesystem;",
                "fn f() { let _ = std::fs::read(\"x\"); }",
                "fn f() { let _ = std :: fs :: metadata(\"x\"); }",
                // 以 fs 为一段的其他路径
                "fn f() { let _ = fs::read_to_string(p); }",
                "use cap_std::fs::Dir;",
                "use std::os::unix::fs::MetadataExt;",
                // 类型与构造
                "fn f() { let _ = OpenOptions::new(); }",
                "use std::io::BufReader;",
                "fn f<R: std::io::Read>(mut r: R) { let mut v = Vec::new(); r.read_to_end(&mut v); }",
                "fn f<R: std::io::Read>(mut r: R) { let mut s = String::new(); r.read_to_string(&mut s); }",
                // File：关联函数、类型标注、引用、泛型、返回类型、impl、use
                "fn f() { let _ = File::open(p); }",
                "fn f() { let _ = File::create(p); }",
                "struct S { file: File }",
                "fn f(file: &mut File) {}",
                "fn f(file: &File) {}",
                "fn f() -> File { todo!() }",
                "fn f() -> Option<File> { None }",
                "fn f(files: Vec<File>) {}",
                "impl std::io::Read for File {}",
                // Path 的文件系统方法：方法调用、路径调用、带空白、别名
                "fn f(p: &Path) -> bool { p.exists() }",
                "fn f(p: &Path) -> bool { p.is_file() }",
                "fn f(p: &Path) -> bool { p.is_dir() }",
                "fn f(p: &Path) { let _ = p.metadata(); }",
                "fn f(p: &Path) { let _ = p.symlink_metadata(); }",
                "fn f(p: &Path) { let _ = p.canonicalize(); }",
                "fn f(p: &Path) { let _ = p.read_link(); }",
                "fn f(p: &Path) { let _ = p.read_dir(); }",
                "fn f(p: &Path) { let _ = p.try_exists(); }",
                // is_symlink 内部是 symlink_metadata：判断“是不是链接”最自然的写法，正是这条边界要拦的
                "fn f(p: &Path) -> bool { p.is_symlink() }",
                "fn f(p: &Path) -> bool { p . is_symlink () }",
                "fn f(p: &std::path::Path) -> bool { std::path::Path::is_symlink(p) }",
                "fn f(v: Vec<&Path>) { let _: Vec<_> = v.into_iter().filter(|p| p.is_symlink()).collect(); }",
                "fn f(v: Vec<&Path>) { let _: Vec<_> = v.into_iter().map(Path::is_symlink).collect(); }",
                "fn f() -> bool { Path::new(\"x\").exists() }",
                "fn f(p: &Path) -> bool { p\n        .exists\n        ()\n}",
                "fn f(p: &Path) -> bool { Path::exists(p) }",
                "fn f(p: &std::path::PathBuf) { let _ = std::path::PathBuf::canonicalize(p); }",
                "fn f(v: Vec<&Path>) { let _: Vec<_> = v.into_iter().filter(|p| Path::is_file(p)).collect(); }",
                "fn f(v: Vec<&Path>) { let _: Vec<_> = v.into_iter().map(Path::metadata).collect(); }",
                "use std::path::Path as P;\nfn f(p: &Path) -> bool { P::is_dir(p) }",
            ] {
                assert!(flagged(path, dirty, "R11"), "{path}：{dirty}");
            }
        }
    }

    #[test]
    fn arc_005_r11_the_allowed_ways_to_name_things_are_not_flagged() {
        for clean in [
            // 枚举变体与匹配分支里的 File 不是文件类型
            "enum EntryType { File, Dir, Link }",
            "enum Kind {\n    File {\n        size: u64,\n    },\n    Note,\n}",
            "fn f(t: EntryType) -> bool { t == EntryType::File }",
            "fn f(t: EntryKind) -> bool { matches!(t, EntryKind::File | EntryKind::Dir) }",
            "impl X { fn f(&self) -> Self { Self::File } }",
            "fn f(t: T) { match t { File => 1, Dir => 2 }; }",
            // 平台层的访问函数与相近的名字
            "fn f(p: &Path) { let _ = clairmap_platform::source::stat(p); }",
            "fn f(p: &Path) { let _ = source::list_dir(p); }",
            "fn f() { let _ = text::read_limited(r, 10); }",
            "fn f(s: &Set) -> bool { s.exists_in(1) && s.metadata_len() > 0 }",
            "fn f() { let exists = true; let metadata = 1; let _ = (exists, metadata); }",
            "fn f(is_file: bool) -> bool { is_file }",
            "fn f(is_symlink: bool) -> bool { is_symlink }\nfn is_symlink_entry() {}",
            "fn is_dir_like() {}",
            "struct Filesystem; struct FileId; fn f(_: FileId) {}",
            "fn f() { let file_name = 1; let _ = file_name; }",
            // 注释与字符串里提到不算
            "// 不使用 std::fs 与 File::open，源文件只经 source\nfn f() {}",
            "/// 不得调用 p.exists() 或 OpenOptions\nfn f() {}",
            "const MESSAGE: &str = \"std::fs::read 与 p.metadata() 与 File\";",
            // 解析 Zone.Identifier 以外的原始读取
            "fn f(p: &Path) { let _ = source::zone_identifier_raw(p); }",
        ] {
            assert!(
                !flagged(INGEST, clean, "R11"),
                "{clean}：{:?}",
                check(INGEST, clean)
            );
        }
    }

    #[test]
    fn arc_005_r11_only_ingest_and_note_non_test_code_is_covered() {
        let dirty = "use std::fs;\nfn f(p: &Path) -> bool { p.exists() }";
        // 其他业务模块、infra、适配层与平台层不受 R11 约束（它们有自己的规则）
        for path in [
            "crates/clairmap-core/src/modules/project/manage.rs",
            "crates/clairmap-core/src/modules/audit/mod.rs",
            "crates/clairmap-core/src/infra/vault/mod.rs",
            "crates/clairmap-core/src/runtime.rs",
            "crates/clairmap-cli/src/main.rs",
            "crates/clairmap-platform/src/source.rs",
        ] {
            assert!(!flagged(path, dirty, "R11"), "{path}");
        }
        // 测试代码免检：`#[cfg(test)] mod`、tests.rs、*_tests.rs、tests/ 目录
        let in_test_module = "fn walk() {}\n#[cfg(test)]\nmod tests {\n    use std::fs;\n    fn f(p: &std::path::Path) -> bool { p.exists() && std::fs::File::open(p).is_ok() }\n}";
        assert!(!flagged(INGEST, in_test_module, "R11"));
        for path in [
            "crates/clairmap-core/src/modules/ingest/tests/walk.rs",
            "crates/clairmap-core/src/modules/ingest/tests.rs",
            "crates/clairmap-core/src/modules/note/add_tests.rs",
            "crates/clairmap-core/src/modules/note/store/tests.rs",
        ] {
            assert!(!flagged(path, dirty, "R11"), "{path}");
        }
        // 测试模块之后的生产代码照常检查，行号指向违规所在行
        let after_test =
            "#[cfg(test)]\nmod tests { use std::fs; }\nfn f(p: &Path) -> bool {\n    p.exists()\n}";
        assert_eq!(rule_lines(INGEST, after_test, "R11"), [4]);
        // 被 `#[cfg(test)] mod x;` 声明的外部文件整体是测试代码
        let declared = [
            SourceFile {
                path: "crates/clairmap-core/src/modules/ingest/mod.rs".to_string(),
                text: "#[cfg(test)]\nmod fault;".to_string(),
            },
            SourceFile {
                path: "crates/clairmap-core/src/modules/ingest/fault.rs".to_string(),
                text: dirty.to_string(),
            },
        ];
        assert!(
            check_files(&declared)
                .iter()
                .all(|violation| violation.rule != "R11")
        );
    }

    #[test]
    fn arc_005_r11_there_is_no_escape_hatch_for_the_filesystem_rule() {
        let text = "// xtask-allow(R11): 只读一下\nfn f(p: &Path) -> bool { p.exists() }";
        let found = check(INGEST, text);
        assert!(
            found.iter().any(|violation| violation.rule == "R11"),
            "豁免标记不起作用：{found:?}"
        );
        assert!(
            found.iter().any(|violation| violation.rule == "R0"),
            "标记本身是违规：{found:?}"
        );
        let same_line = "fn f(p: &Path) -> bool { p.exists() } // xtask-allow(R11): 理由";
        assert!(flagged(INGEST, same_line, "R11"));
    }

    #[test]
    fn arc_005_r11_a_line_is_reported_once_with_the_first_thing_found() {
        let found = rule_lines(INGEST, "use std::fs::File;\nfn f() {}", "R11");
        assert_eq!(found, [1], "同一行只报一次");
        let message = &check(INGEST, "fn f(p: &Path) -> bool { p.exists() }")[0].message;
        assert!(
            message.contains("exists") && message.contains("clairmap_platform::source"),
            "{message}"
        );
    }

    /// 导入与随手记没有任何启动子进程的合法用途（打开外部程序、`xdg-open`、Shell 命令）：`std::process` 与 `Command`
    /// 在两个模块的非测试代码里都要被 R11 拦住。
    #[test]
    fn arc_005_r11_ingest_and_note_code_cannot_start_child_processes() {
        for path in [
            INGEST,
            NOTE,
            "crates/clairmap-core/src/modules/ingest/store/items.rs",
        ] {
            for dirty in [
                "use std::process::Command;",
                "use std::process;",
                "use std::process::{Command, Stdio};",
                "use std::{io, process};",
                "use std::{io::{self, Read}, process::{Command, Stdio}};",
                "use ::std::process as proc;",
                "fn f() { let _ = std::process::Command::new(\"cat\"); }",
                "fn f() { let _ = std :: process :: Command::new(\"open\"); }",
                "fn f() { std::process::exit(1); }",
                "fn f() { let _ = Command::new(\"xdg-open\"); }",
                "fn f(c: &mut Command) {}",
                "fn f() -> Option<Command> { None }",
                "use std::process;\nfn f() { let _ = process::Command::new(\"cat\"); }",
                "use std::process as p;\nfn f() { let _ = p::Command::new(\"cat\"); }\nfn g() { process::abort(); }",
                "fn f() { let _ = tokio::process::Command::new(\"cat\"); }",
                // `id` 之外的 std::process 成员、同一个分组里带别的成员、前缀相同的名字，都不算那个例外
                "use std::process::{id, Command};",
                "use std::process::{self, id};",
                "fn f() -> u32 { std::process::identity() }",
                "fn f() -> u32 { std::process::id_of() }",
                "fn f() { let _ = std::process::id(); let _ = std::process::abort(); }",
            ] {
                let found = check(path, dirty);
                assert!(
                    found
                        .iter()
                        .any(|v| v.rule == "R11" && v.message.contains("子进程")),
                    "{path}：{dirty}：{found:?}"
                );
            }
            // 允许的写法：相近的名字、注释与字符串里提到
            for clean in [
                "fn f() { let command = 1; let _ = command; }",
                "struct ImportCommand; struct CommandId; fn process_file() {} fn f(batch_process: u8) {}",
                "fn f() { process_file(); let processing = 1; let _ = processing; }",
                // std::process::id()：只读本进程的编号，不启动子进程（退避抖动用它）
                "fn f() -> u32 { std::process::id() }",
                "fn f() -> u64 { u64::from(std :: process :: id ()) << 24 }",
                "use std::process::id;\nfn f() -> u32 { id() }",
                "// 不启动 std::process::Command，也不调用 xdg-open\nfn f() {}",
                "const M: &str = \"std::process::Command::new\";",
                "mod processes { pub fn run() {} }\nfn f() { processes::run(); }",
            ] {
                assert!(
                    !flagged(path, clean, "R11"),
                    "{path}：{clean}：{:?}",
                    check(path, clean)
                );
            }
            // 测试代码免检（测试要用 attrib、icacls、mkfifo 摆弄资料树）
            let in_test_module = "fn walk() {}\n#[cfg(test)]\nmod tests {\n    use std::process::Command;\n    fn f() { let _ = std::process::Command::new(\"attrib\"); }\n}";
            assert!(!flagged(path, in_test_module, "R11"), "{path}");
            // 测试模块之后的生产代码照常检查
            let after_test = "#[cfg(test)]\nmod tests { use std::process::Command; }\nfn f() {\n    let _ = Command::new(\"cat\");\n}";
            assert_eq!(rule_lines(path, after_test, "R11"), [4], "{path}");
        }
        for path in [
            "crates/clairmap-core/src/modules/ingest/tests/walk.rs",
            "crates/clairmap-core/src/modules/ingest/tests.rs",
            "crates/clairmap-core/src/modules/note/add_tests.rs",
        ] {
            assert!(
                !flagged(
                    path,
                    "use std::process::Command;\nfn f() { let _ = Command::new(\"cat\"); }",
                    "R11"
                ),
                "{path}"
            );
        }
        // 其他位置有自己的规则：适配层、别的业务模块、infra、平台层可以启动子进程（剪贴板、外部程序）
        for path in [
            "crates/clairmap-cli/src/main.rs",
            "crates/clairmap-core/src/modules/project/manage.rs",
            "crates/clairmap-core/src/infra/vault/mod.rs",
            "crates/clairmap-platform/src/clipboard.rs",
        ] {
            assert!(
                !flagged(
                    path,
                    "use std::process::Command;\nfn f() { let _ = Command::new(\"cat\"); }",
                    "R11"
                ),
                "{path}"
            );
        }
        // 没有逃生口
        let hatch = "// xtask-allow(R11): 理由\nfn f() { let _ = Command::new(\"cat\"); }";
        let found = check(INGEST, hatch);
        assert!(found.iter().any(|violation| violation.rule == "R11"));
        assert!(found.iter().any(|violation| violation.rule == "R0"));
    }

    /// ADR-0032 的 `ingest/file.rs`：整个核心里唯一可以调用 `parse_zone_identifier` 的文件（D31）。
    const ZONE_FILE: &str = "crates/clairmap-core/src/modules/ingest/file.rs";

    /// `ingest/file.rs` 里唯一的调用点。
    const ONE_CALL: &str = "fn f(b: &[u8]) { let _ = source::parse_zone_identifier(b); }";

    /// 不在平台层（源文件访问层）也不是 `file.rs` 的非测试文件：导入与随手记的其他文件、别的业务模块、infra、
    /// 核心的其余文件、适配层与别的 crate。
    const ZONE_OUTSIDE: [&str; 17] = [
        INGEST,
        NOTE,
        "crates/clairmap-core/src/modules/ingest/content.rs",
        "crates/clairmap-core/src/modules/ingest/store/provenance.rs",
        "crates/clairmap-core/src/modules/note/store/mod.rs",
        // 名字相近的文件不是 file.rs
        "crates/clairmap-core/src/modules/ingest/file_tests_helper.rs",
        "crates/clairmap-core/src/modules/note/file.rs",
        "crates/clairmap-core/src/modules/project/file.rs",
        // 不在导入与随手记里的位置：R11 的 Zone.Identifier 规则对整个 crates/ 生效
        "crates/clairmap-core/src/commands/ingest.rs",
        "crates/clairmap-core/src/modules/report.rs",
        "crates/clairmap-core/src/modules/project/manage.rs",
        "crates/clairmap-core/src/infra/vault/mod.rs",
        "crates/clairmap-core/src/runtime.rs",
        "crates/clairmap-cli/src/render.rs",
        "crates/clairmap-cli/src/main.rs",
        "crates/clairmap-contracts/src/ingest.rs",
        // 平台层里不是 source.rs 的文件也不行
        "crates/clairmap-platform/src/lib.rs",
    ];

    /// D31：Zone.Identifier 的解析只准经 `ingest/file.rs` 里 `parse_zone_identifier` 的唯一调用点（允许与禁止两面）。
    #[test]
    fn arc_005_r11_zone_identifier_parsing_is_confined_to_one_call_point() {
        // 允许：file.rs 的非测试代码里恰好一处调用；`use` 导入本身不算调用；也可以读原始字节
        for clean in [
            ONE_CALL,
            "use clairmap_platform::source::{self, parse_zone_identifier};\nfn f(b: &[u8]) { let _ = parse_zone_identifier(b); }",
            "use clairmap_platform::source::parse_zone_identifier;\nfn f(p: &Path) { let _ = source::zone_identifier_raw(p); }\nfn g(raw: &Zeroizing<Vec<u8>>) { let _ = parse_zone_identifier(raw).map(ZoneMeta::from); }",
            "fn f(raw: &Zeroizing<Vec<u8>>) { let _ = source::parse_zone_identifier(raw).map(ZoneMeta::from); }",
            // 注释与字符串里提到不算调用
            "// 解析只经 parse_zone_identifier\nconst NOTE: &str = \"parse_zone_identifier\";\nfn f(b: &[u8]) { let _ = source::parse_zone_identifier(b); }",
        ] {
            assert!(
                !flagged(ZONE_FILE, clean, "R11"),
                "{clean}：{:?}",
                check(ZONE_FILE, clean)
            );
        }
        // 禁止：file.rs 里用读取加解析的组合函数与清洗函数（它们会丢掉原始字节或绕过唯一调用点）
        for dirty in [
            "fn f(p: &Path) { let _ = source::zone_identifier(p); }",
            "use clairmap_platform::source::zone_identifier;",
            "fn f(v: &str) { let _ = source::sanitize_zone_value(v); }",
        ] {
            let text = format!("{ONE_CALL}\n{dirty}");
            assert_eq!(rule_lines(ZONE_FILE, &text, "R11"), [2], "{dirty}");
        }
        // 禁止：不是恰好一处。没有调用（只有 `use`、只有测试里的调用、文件里什么也没有），或者有第二处
        for none in [
            "fn f() {}",
            "use clairmap_platform::source::parse_zone_identifier;",
            "#[cfg(test)]\nmod tests { fn f(b: &[u8]) { let _ = source::parse_zone_identifier(b); } }",
        ] {
            let found = check(ZONE_FILE, none);
            let found: Vec<_> = found.iter().filter(|v| v.rule == "R11").collect();
            assert_eq!(found.len(), 1, "{none}：{found:?}");
            assert!(
                found[0].message.contains("找不到") && found[0].message.contains(ZONE_FILE),
                "{found:?}"
            );
        }
        let two = format!(
            "{ONE_CALL}\nfn g(b: &[u8]) {{\n    let _ = source::parse_zone_identifier(b);\n}}"
        );
        assert_eq!(
            rule_lines(ZONE_FILE, &two, "R11"),
            [3],
            "第二处调用报在它自己的行"
        );
        let same_line = "fn f(a: &[u8], b: &[u8]) { let _ = (source::parse_zone_identifier(a), source::parse_zone_identifier(b)); }";
        assert_eq!(
            rule_lines(ZONE_FILE, same_line, "R11"),
            [1],
            "同一行的第二处也要报"
        );
        let three =
            format!("{two}\nfn h(b: &[u8]) {{ let _ = source::parse_zone_identifier(b); }}");
        assert_eq!(rule_lines(ZONE_FILE, &three, "R11"), [3, 5]);
        // 禁止：用别名把调用藏起来（`as` 之后的调用看不出来）
        for aliased in [
            "use clairmap_platform::source::parse_zone_identifier as pzi;\nfn f(b: &[u8]) { let _ = pzi(b); }",
            "use clairmap_platform::source::{self, parse_zone_identifier as pzi};\nfn f(b: &[u8]) { let _ = pzi(b); }",
            "use clairmap_platform::source::parse_zone_identifier\n    as pzi;",
        ] {
            let text = format!("{ONE_CALL}\n{aliased}");
            let found = check(ZONE_FILE, &text);
            assert!(
                found
                    .iter()
                    .any(|v| v.rule == "R11" && v.message.contains("别名")),
                "{aliased}：{found:?}"
            );
        }
        // 测试代码里的调用不算：既不算违规，也不计入“恰好一处”
        let with_test = format!(
            "#[cfg(test)]\nmod tests {{ fn f(b: &[u8]) {{ let _ = source::parse_zone_identifier(b); let _ = source::zone_identifier(p); }} }}\n{ONE_CALL}"
        );
        assert!(
            !flagged(ZONE_FILE, &with_test, "R11"),
            "{:?}",
            check(ZONE_FILE, &with_test)
        );
        // file.rs 里测试模块之后的非测试代码照常检查，行号指向违规所在行
        let after_test = format!(
            "#[cfg(test)]\nmod tests {{ fn f(p: &Path) {{ let _ = source::zone_identifier(p); }} }}\nfn g(p: &Path) {{\n    let _ = source::zone_identifier(p);\n}}\n{ONE_CALL}"
        );
        assert_eq!(rule_lines(ZONE_FILE, &after_test, "R11"), [4]);

        // 禁止：任何别的非测试文件里出现解析函数（含 parse_zone_identifier），不论是路径调用还是 use；
        // 范围是整个 crates/，不只是导入与随手记（适配层、别的业务模块、infra 一样）
        for dirty in [
            "fn f(b: &[u8]) { let _ = source::parse_zone_identifier(b); }",
            "fn f(b: &[u8]) { let _ = clairmap_platform::source::parse_zone_identifier(b); }",
            "fn f(p: &Path) { let _ = source::zone_identifier(p); }",
            "use clairmap_platform::source::{parse_zone_identifier, zone_identifier_raw};",
            "fn f(v: &str) { let _ = source::sanitize_zone_value(v); }",
            "use clairmap_platform::source::parse_zone_identifier as parse;",
            "fn f(b: &[u8]) { let _ = [b].map(source::parse_zone_identifier); }",
        ] {
            for path in ZONE_OUTSIDE {
                assert!(flagged(path, dirty, "R11"), "{path}：{dirty}");
            }
        }
        // 报错信息指出唯一调用点在哪里
        for path in ZONE_OUTSIDE {
            let found = check(path, ONE_CALL);
            let message = &found
                .iter()
                .find(|v| v.rule == "R11")
                .unwrap_or_else(|| panic!("{path} 应被报错"))
                .message;
            assert!(message.contains(ZONE_FILE), "{path}：{message}");
        }
        // 原始读取与相近的名字在任何地方都允许
        for clean in [
            "fn f(p: &Path) { let _ = source::zone_identifier_raw(p); }",
            "struct ZoneIdentifierRaw; fn zone_identifier_like() {} fn my_parse_zone_identifier_x() {}",
            "// 解析只经 parse_zone_identifier\nconst NOTE: &str = \"sanitize_zone_value zone_identifier\";",
        ] {
            for path in ZONE_OUTSIDE {
                assert!(!flagged(path, clean, "R11"), "{path}：{clean}");
            }
        }
        // 测试代码可以调用（它们是平台层的纯函数）：测试模块、tests/ 目录、被 `#[cfg(test)] mod x;` 声明的文件
        let in_test_module = "#[cfg(test)]\nmod tests { fn f(b: &[u8]) { let _ = source::parse_zone_identifier(b); let _ = source::zone_identifier(p); } }";
        for path in ZONE_OUTSIDE {
            assert!(!flagged(path, in_test_module, "R11"), "{path}");
        }
        let call = "fn f(b: &[u8]) { let _ = source::parse_zone_identifier(b); let _ = source::zone_identifier(p); let _ = source::sanitize_zone_value(v); }";
        for path in [
            "crates/clairmap-core/src/modules/ingest/tests/zone.rs",
            "crates/clairmap-core/src/modules/note/tests/support.rs",
            "crates/clairmap-core/src/modules/ingest/tests.rs",
            "crates/clairmap-core/src/modules/report_tests.rs",
            "crates/clairmap-cli/tests/import_e2e.rs",
            "crates/clairmap-platform/tests/source.rs",
        ] {
            assert!(!flagged(path, call, "R11"), "{path}");
        }
        let declared = [
            SourceFile {
                path: "crates/clairmap-cli/src/main.rs".to_string(),
                text: "#[cfg(test)]\nmod zone_checks;".to_string(),
            },
            SourceFile {
                path: "crates/clairmap-cli/src/zone_checks.rs".to_string(),
                text: call.to_string(),
            },
        ];
        assert!(
            check_files(&declared)
                .iter()
                .all(|violation| violation.rule != "R11")
        );
        // 平台层的源文件访问层定义这些函数，不受约束（文件或目录形式）
        for path in [
            SOURCE_ACCESS_FILE,
            "crates/clairmap-platform/src/source/zone.rs",
        ] {
            assert!(!flagged(path, call, "R11"), "{path}");
        }
        // 没有逃生口
        let hatch = "// xtask-allow(R11): 理由\nfn f(b: &[u8]) { let _ = source::parse_zone_identifier(b); }";
        for path in [INGEST, "crates/clairmap-cli/src/render.rs"] {
            let found = check(path, hatch);
            assert!(found.iter().any(|violation| violation.rule == "R11"));
            assert!(found.iter().any(|violation| violation.rule == "R0"));
        }
    }

    #[test]
    fn arc_005_r12_encoding_rs_is_only_allowed_in_the_text_module() {
        let use_it = "use encoding_rs::GB18030;\nfn f() { let _ = encoding_rs::UTF_8; }";
        assert_eq!(
            rule_lines("crates/clairmap-core/src/text.rs", use_it, "R12"),
            Vec::<usize>::new()
        );
        // ADR-0035 D52 第 2 点：worker 一侧只在编码识别与流式解码那一个文件里
        assert_eq!(
            rule_lines(
                "crates/clairmap-worker/src/kinds/text/encoding.rs",
                use_it,
                "R12"
            ),
            Vec::<usize>::new()
        );
        for path in [
            "crates/clairmap-core/src/modules/note/add.rs",
            "crates/clairmap-core/src/modules/ingest/content.rs",
            "crates/clairmap-core/src/commands/note.rs",
            "crates/clairmap-core/src/modules/note/tests/basics.rs",
            "crates/clairmap-cli/src/main.rs",
            "crates/clairmap-platform/src/clipboard.rs",
            "crates/clairmap-contracts/src/note.rs",
            // 名字相近的文件不是 text.rs
            "crates/clairmap-core/src/text_tests.rs",
            "crates/clairmap-core/src/modules/text.rs",
            "crates/clairmap-worker/src/kinds/text/plain.rs",
            "crates/clairmap-worker/src/kinds/text/dispatch.rs",
            "crates/clairmap-worker/src/main.rs",
            "crates/clairmap-worker/src/kinds/text/encoding_tests.rs",
            "crates/clairmap-worker/tests/encoding.rs",
        ] {
            assert_eq!(rule_lines(path, use_it, "R12"), [1, 2], "{path}");
        }
        // 注释、字符串里提到与相近的标识符不算
        for clean in [
            "// 只用 encoding_rs 做转码\nfn f() {}",
            "const NOTE: &str = \"encoding_rs\";",
            "fn encoding_rs_helper() {} struct my_encoding_rs_box;",
        ] {
            assert_eq!(
                rule_lines("crates/clairmap-core/src/modules/note/add.rs", clean, "R12"),
                Vec::<usize>::new(),
                "{clean}"
            );
        }
        // 没有逃生口
        let hatch = "// xtask-allow(R12): 理由\nuse encoding_rs::UTF_8;";
        let found = check("crates/clairmap-core/src/modules/note/add.rs", hatch);
        assert!(found.iter().any(|violation| violation.rule == "R12"));
        assert!(found.iter().any(|violation| violation.rule == "R0"));
    }

    #[test]
    fn arc_005_r12_the_source_access_layer_cannot_reference_network_types() {
        for dirty in [
            "use std::net::TcpStream;",
            "use std::net;",
            "use std::{io, net};",
            "use std::{io::{self, Read}, net::{IpAddr, SocketAddr}};",
            "use core::net::IpAddr;",
            "use ::std::net::UdpSocket as Socket;",
            "fn f() { let _ = std :: net :: TcpStream::connect(a); }",
            "fn f(a: SocketAddr) {}",
            "fn f(a: IpAddr) {}",
            "fn f<A: ToSocketAddrs>(a: A) {}",
            "fn f() { let _ = reqwest::blocking::get(u); }",
            "fn f() { let _ = ureq::get(u); }",
            "use hyper::Client;",
            "use url::Url;",
            "fn f(u: &str) { let _ = url::Url::parse(u); }",
            "use http::Uri;",
            "extern crate curl;",
            // 其余的 HTTP / URL 类 crate：路径调用、use、extern crate 三种写法
            "fn f() { let _ = isahc::get(u); }",
            "use isahc::Request;",
            "extern crate isahc;",
            "fn f() { let _ = surf::get(u); }",
            "use surf::Client;",
            "fn f() { let _ = attohttpc::get(u); }",
            "use attohttpc::RequestBuilder;",
            "use h2::client;",
            "extern crate h2;",
            "fn f(u: &str) { let _ = http::Uri::try_from(u); }",
            "fn f() { let _ = curl::easy::Easy::new(); }",
            "use reqwest;",
            "use ureq::Agent;",
            "use minreq::get;",
            "use httparse::Request;",
            "use ::url::Url;",
            "fn f() { let _ = libc::socket(2, 1, 0); }",
            "fn f() { let _ = libc::getaddrinfo(a, b, c, d); }",
            "use windows_sys::Win32::Networking::WinSock::WSAStartup;",
            "use windows_sys::Win32::Networking::WinHttp::WinHttpOpen;",
        ] {
            for path in [
                SOURCE_ACCESS_FILE,
                "crates/clairmap-platform/src/source/zone.rs",
            ] {
                assert!(flagged(path, dirty, "R12"), "{path}：{dirty}");
            }
        }
        // 允许的写法：文件与 I/O、字符串里的网址、注释、相近的名字
        let clean = "use std::io::{self, Read};\nuse std::path::Path;\nuse std::ffi::OsStr;\n// 不访问 http://example.test，也不引用 std::net\nconst HOST: &str = \"https://example.test/?ZoneId=3\";\npub fn parse_zone_identifier(bytes: &[u8]) -> Option<()> { let _ = (bytes, \"url\", \"HostUrl=https://x.test\"); None }\nstruct Network; fn ignet() {} fn http_like(origin_url: &str) {}\nfn g() { let url = \"https://example.test/\"; let http = 1; let h2 = 2; let surf = 3; let curl = 4; let _ = (url, http, h2, surf, curl); }\n#[cfg(windows)]\nuse windows_sys::Win32::Storage::FileSystem::CreateFileW;";
        assert_eq!(
            rule_lines(SOURCE_ACCESS_FILE, clean, "R12"),
            Vec::<usize>::new()
        );
        // 只检查源文件访问层：别的文件可以用网络类型（R12 不管它们）
        let net = "use std::net::TcpStream;";
        for path in [
            "crates/clairmap-platform/src/clipboard.rs",
            "crates/clairmap-core/src/infra/mod.rs",
            "crates/clairmap-cli/src/main.rs",
        ] {
            assert!(!flagged(path, net, "R12"), "{path}");
        }
        // 没有逃生口：测试代码也不例外（Zone.Identifier 的 URL 测试用字符串，不需要网络类型）
        let in_test = "#[cfg(test)]\nmod tests { use std::net::IpAddr; }";
        assert!(flagged(SOURCE_ACCESS_FILE, in_test, "R12"));
        let hatch = "// xtask-allow(R12): 理由\nuse std::net::IpAddr;";
        let found = check(SOURCE_ACCESS_FILE, hatch);
        assert!(found.iter().any(|violation| violation.rule == "R12"));
        assert!(found.iter().any(|violation| violation.rule == "R0"));
    }

    #[test]
    fn arc_005_r15_network_types_only_in_the_llm_module() {
        for dirty in [
            "use std::net::TcpStream;",
            "use std::{io, net};",
            "fn f(a: SocketAddr) {}",
            "fn f() { let _ = std::net::TcpStream::connect(a); }",
            "use rustls::ClientConfig;",
            "use ring::digest;",
            "fn f() { let _ = webpki_roots::TLS_SERVER_ROOTS; }",
            "extern crate rustls_native_certs;",
            "use reqwest::blocking::Client;",
            "fn f() { let _ = libc::connect(a, b, c); }",
        ] {
            for path in [
                "crates/clairmap-core/src/modules/note/add.rs",
                "crates/clairmap-core/src/commands/llm.rs",
                "crates/clairmap-core/src/infra/mod.rs",
                "crates/clairmap-core/src/modules/llm_helper.rs",
                "crates/clairmap-cli/src/main.rs",
            ] {
                assert!(flagged(path, dirty, "R15"), "{path}：{dirty}");
            }
            // 语义分析模块自己可以用
            for path in [
                "crates/clairmap-core/src/modules/llm/net/http.rs",
                "crates/clairmap-core/src/modules/llm/gate.rs",
                super::LLM_MODULE_FILE,
            ] {
                assert!(!flagged(path, dirty, "R15"), "{path}：{dirty}");
            }
            // worker 与平台 crate 的沙箱自检不归 R15
            for path in [
                "crates/clairmap-worker/src/main.rs",
                "crates/clairmap-platform/src/sandbox_unix.rs",
                "crates/clairmap-contracts/src/worker.rs",
            ] {
                assert!(!flagged(path, dirty, "R15"), "{path}：{dirty}");
            }
        }
        // 调用语义分析模块的公开接口、字符串里的网址、相近的名字都不算
        let clean = "use crate::modules::llm::{self, RunRequest};\nconst HINT: &str = \"https://example.test/\";\nfn f() { let string = 1; let ring_size = 2; let _ = (string, ring_size); let _ = llm::run(e); }\nfn g(s: String) -> usize { s.len() }";
        assert_eq!(
            rule_lines("crates/clairmap-core/src/commands/llm.rs", clean, "R15"),
            Vec::<usize>::new()
        );
        // 测试代码不例外，也没有逃生口
        let in_test = "#[cfg(test)]\nmod tests { use std::net::TcpListener; }";
        assert!(flagged(
            "crates/clairmap-core/src/commands/tests.rs",
            in_test,
            "R15"
        ));
        let hatch = "// xtask-allow(R15): 理由\nuse std::net::IpAddr;";
        let found = check("crates/clairmap-cli/src/main.rs", hatch);
        assert!(found.iter().any(|violation| violation.rule == "R15"));
        assert!(found.iter().any(|violation| violation.rule == "R0"));
    }

    fn temp_root() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        std::env::temp_dir().join(format!(
            "clairmap-xtask-boundary-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ))
    }

    fn write(root: &std::path::Path, relative: &str, text: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
        std::fs::write(path, text).expect("写文件");
    }

    /// 关键文件改名或挪走时，R11、R12 不能悄悄失效：核心、平台 crate 在场而文件不在就报错。
    #[test]
    fn arc_005_r12_missing_text_or_source_file_is_reported_instead_of_silently_passing() {
        let root = temp_root();
        let _ = std::fs::remove_dir_all(&root);
        write(
            &root,
            "crates/clairmap-contracts/src/config.rs",
            "pub struct Config { pub data_dir: Option<String> }",
        );
        write(&root, "crates/clairmap-core/src/lib.rs", "pub fn f() {}");
        write(
            &root,
            "crates/clairmap-platform/src/lib.rs",
            "pub fn g() {}",
        );
        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        assert_eq!(errors.len(), 2, "{errors:#?}");
        assert!(
            errors
                .iter()
                .any(|e| e.contains(ENCODING_FILE) && e.contains("R12"))
        );
        assert!(
            errors
                .iter()
                .any(|e| e.contains(SOURCE_ACCESS_FILE) && e.contains("R12"))
        );

        // 补上两个文件之后通过；源文件访问层改成 source/ 目录也认
        write(&root, ENCODING_FILE, "pub fn decode() {}");
        write(
            &root,
            "crates/clairmap-platform/src/source/mod.rs",
            "pub fn stat() {}",
        );
        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        assert!(errors.is_empty(), "{errors:#?}");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// 真实的工作区：两条规则的目标文件都在，且现有代码满足它们。
    #[test]
    fn arc_005_r11_r12_the_real_workspace_satisfies_the_source_boundary_rules() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 位于工作区根目录下");
        for file in [ENCODING_FILE, SOURCE_ACCESS_FILE, WORKER_ENCODING_FILE] {
            assert!(root.join(file).is_file(), "{file} 应存在");
        }
        let mut errors = Vec::new();
        check_workspace(root, &mut errors).expect("扫描");
        let boundary: Vec<_> = errors
            .iter()
            .filter(|error| error.contains("[R11]") || error.contains("[R12]"))
            .collect();
        assert!(boundary.is_empty(), "{boundary:#?}");
    }
}

#[cfg(test)]
mod sandbox_rule_tests {
    use super::{SourceFile, Violation, check_files, check_workspace};

    fn check(path: &str, text: &str) -> Vec<Violation> {
        check_files(&[SourceFile {
            path: path.to_string(),
            text: text.to_string(),
        }])
    }

    fn rule_lines(path: &str, text: &str, rule: &str) -> Vec<usize> {
        check(path, text)
            .into_iter()
            .filter(|violation| violation.rule == rule)
            .map(|violation| violation.line)
            .collect()
    }

    fn flagged(path: &str, text: &str, rule: &str) -> bool {
        !rule_lines(path, text, rule).is_empty()
    }

    /// R11 扩到解析模块：`modules/parse.rs` 与 `modules/parse/` 目录两种写法都受检。
    #[test]
    fn arc_005_r11_parse_and_extract_modules_cannot_touch_the_filesystem_or_spawn() {
        for path in [
            "crates/clairmap-core/src/modules/parse.rs",
            "crates/clairmap-core/src/modules/parse/mod.rs",
            "crates/clairmap-core/src/modules/parse/consumer.rs",
            "crates/clairmap-core/src/modules/parse/store/tasks.rs",
            // 切片 8 起抽取模块也归 R11（ADR-0039 D93 第 3 点：核心里的 CPU 计算，只读库里的 IR，不碰文件系统与子进程）。
            "crates/clairmap-core/src/modules/extract.rs",
            "crates/clairmap-core/src/modules/extract/mod.rs",
            "crates/clairmap-core/src/modules/extract/run.rs",
            "crates/clairmap-core/src/modules/extract/store/mod.rs",
        ] {
            for dirty in [
                "use std::fs;",
                "fn f() { let _ = std::fs::read(\"x\"); }",
                "fn f(p: &Path) -> bool { p.exists() }",
                "fn f() { let _ = File::open(p); }",
                "use std::process::Command;",
                "fn f() { let _ = Command::new(\"x\"); }",
                "use std::{io, process};",
            ] {
                assert!(flagged(path, dirty, "R11"), "{path}：{dirty}");
            }
            // 测试代码与本进程编号不受限
            for clean in [
                "#[cfg(test)]\nmod tests {\n    use std::fs;\n    fn t() { let _ = std::process::Command::new(\"x\"); }\n}",
                "fn f() -> u32 { std::process::id() }",
                "fn f(spec: &CommandSpec) {}",
            ] {
                assert!(!flagged(path, clean, "R11"), "{path}：{clean}");
            }
        }
        // 别的业务模块不受这条约束
        assert!(!flagged(
            "crates/clairmap-core/src/modules/project/mod.rs",
            "use std::fs;",
            "R11"
        ));
    }

    #[test]
    fn arc_005_r13_core_non_test_code_cannot_use_process_command() {
        for path in [
            "crates/clairmap-core/src/lib.rs",
            "crates/clairmap-core/src/infra/sandbox/worker.rs",
            "crates/clairmap-core/src/modules/extract/mod.rs",
            "crates/clairmap-core/build.rs",
        ] {
            for dirty in [
                "use std::process::Command;",
                "use std::process::{Command, Stdio};",
                "use std::process::{\n    Stdio,\n    Command,\n};",
                "use std::{io, process::Command};",
                "use std::{io, process::{Command}};",
                "use ::std::process::Command as Cmd;",
                "fn f() { let _ = std::process::Command::new(\"x\"); }",
                "fn f() { let _ = std :: process :: Command :: new(\"x\"); }",
                "use std::process;\nfn f() { let _ = process::Command::new(\"x\"); }",
                "use std::process::*;",
                "use std::process as p;",
            ] {
                assert!(flagged(path, dirty, "R13"), "{path}：{dirty}");
            }
        }
        let path = "crates/clairmap-core/src/doctor.rs";
        for clean in [
            "fn f() -> u32 { std::process::id() }",
            "use std::process::ExitCode;",
            "use std::process::{ExitCode, Stdio};",
            "fn f(command: &CommandSpec) {}",
            "enum Command { Import, Note }\nfn f(c: Command) {}",
            "use std::os::windows::process::CommandExt;",
            "// 不用 std::process::Command\nfn f() {}",
            "const S: &str = \"std::process::Command\";",
            // 测试代码豁免
            "#[cfg(test)]\nmod tests {\n    use std::process::Command;\n}",
        ] {
            assert!(!flagged(path, clean, "R13"), "{clean}");
        }
        for test_file in [
            "crates/clairmap-core/src/modules/ingest/tests/walk.rs",
            "crates/clairmap-core/src/commands/key_tests.rs",
            "crates/clairmap-core/tests/e2e.rs",
        ] {
            assert!(
                !flagged(
                    test_file,
                    "fn t() { let _ = std::process::Command::new(\"x\"); }",
                    "R13"
                ),
                "{test_file}"
            );
        }
        // 只约束核心
        for other in [
            "crates/clairmap-cli/src/main.rs",
            "crates/clairmap-platform/src/clipboard.rs",
            "crates/clairmap-worker/src/main.rs",
        ] {
            assert!(
                !flagged(other, "use std::process::Command;", "R13"),
                "{other}"
            );
        }
        // 行号准确，一行只报一次
        assert_eq!(
            rule_lines(
                "crates/clairmap-core/src/lib.rs",
                "fn a() {}\nuse std::process::{Command, Stdio}; use std::process::Command;\n",
                "R13"
            ),
            [2]
        );
    }

    #[test]
    fn arc_005_r14_sandbox_launch_is_called_only_from_core_infra_sandbox() {
        let dirty = [
            "use clairmap_platform::sandbox::launch;",
            "use clairmap_platform::sandbox::{self, launch};",
            "use clairmap_platform::sandbox::{\n    LaunchSpec,\n    launch_unconfined,\n};",
            "use clairmap_platform::{sandbox::{launch}, source};",
            "fn f(spec: &LaunchSpec<'_>) { let _ = clairmap_platform::sandbox::launch(spec); }",
            "use clairmap_platform::sandbox;\nfn f(s: &LaunchSpec<'_>) { let _ = sandbox::launch(s); }",
            "fn f(s: &LaunchSpec<'_>) { let _ = ::clairmap_platform::sandbox :: launch_unconfined(s); }",
            "use clairmap_platform::sandbox::*;",
            "use clairmap_platform::sandbox as sb;",
        ];
        for path in [
            "crates/clairmap-core/src/modules/parse/consumer.rs",
            "crates/clairmap-core/src/infra/jobs/mod.rs",
            "crates/clairmap-core/src/doctor.rs",
            "crates/clairmap-core/src/infra/sandboxes.rs",
            "crates/clairmap-cli/src/main.rs",
            "crates/clairmap-worker/src/main.rs",
        ] {
            for text in dirty {
                assert!(flagged(path, text, "R14"), "{path}：{text}");
            }
        }
        // infra/sandbox（目录与改目录之前的单文件）可以调用
        for path in [
            "crates/clairmap-core/src/infra/sandbox/worker.rs",
            "crates/clairmap-core/src/infra/sandbox/mod.rs",
            "crates/clairmap-core/src/infra/sandbox.rs",
        ] {
            for text in &dirty[..7] {
                assert!(!flagged(path, text, "R14"), "{path}：{text}");
            }
            // 但不得再导出
            for reexport in [
                "pub use clairmap_platform::sandbox::launch;",
                "pub(crate) use clairmap_platform::sandbox::{LaunchSpec, launch};",
                "pub(super) use clairmap_platform::sandbox::launch_unconfined as start;",
            ] {
                assert!(flagged(path, reexport, "R14"), "{path}：{reexport}");
            }
            assert!(
                !flagged(
                    path,
                    "pub(crate) use clairmap_platform::sandbox::{LaunchSpec, Sandboxed};\npub(crate) fn trial_launch() {}",
                    "R14"
                ),
                "{path}"
            );
        }
        // 平台 crate 自己、测试代码、只用类型与别的函数：不报
        assert!(!flagged(
            "crates/clairmap-platform/src/sandbox.rs",
            "pub fn launch() {}\nfn g() { let _ = sandbox::launch(); }",
            "R14"
        ));
        for clean in [
            "#[cfg(test)]\nmod tests {\n    use clairmap_platform::sandbox::launch_unconfined;\n}",
            "use clairmap_platform::sandbox::{LaunchSpec, Readback, probe};",
            "fn f() { let _ = clairmap_platform::sandbox::probe(); }",
            "fn f() -> u32 { trial_launch() }",
            "// sandbox::launch 只在 infra/sandbox 里调用\nfn f() {}",
            "const S: &str = \"sandbox::launch\";",
        ] {
            assert!(
                !flagged("crates/clairmap-core/src/doctor.rs", clean, "R14"),
                "{clean}"
            );
        }
        assert!(!flagged(
            "crates/clairmap-core/tests/broker.rs",
            "use clairmap_platform::sandbox::launch_unconfined;",
            "R14"
        ));
    }

    #[test]
    fn arc_005_r14_confine_functions_are_called_only_from_the_worker() {
        let dirty = [
            "use clairmap_platform::sandbox::confine::first_line;",
            "fn f() { let _ = clairmap_platform::sandbox::confine::lock_down(&spec); }",
            "use clairmap_platform::sandbox::confine;\nfn f() { let _ = confine::net_self_check(a, t); }",
            "use clairmap_platform::sandbox::confine::{LockSpec, list_fds};",
            "use clairmap_platform::sandbox::{confine::{\n    fd_self_check,\n}};",
            "fn f() -> ! { confine::exit_reserved(80) }",
            "fn f() { let _ = confine::probe_roots(&[]); let _ = confine::path_self_check(&s); }",
            "use clairmap_platform::sandbox::confine::*;",
            "use clairmap_platform::sandbox::{confine as c};",
        ];
        for path in [
            "crates/clairmap-core/src/infra/sandbox/worker.rs",
            "crates/clairmap-core/src/modules/parse/mod.rs",
            "crates/clairmap-cli/src/main.rs",
        ] {
            for text in dirty {
                assert!(flagged(path, text, "R14"), "{path}：{text}");
            }
        }
        // worker 可以调用；平台 crate 自己不受检
        for path in [
            "crates/clairmap-worker/src/main.rs",
            "crates/clairmap-worker/src/startup.rs",
            "crates/clairmap-platform/src/sandbox.rs",
        ] {
            for text in dirty {
                assert!(!flagged(path, text, "R14"), "{path}：{text}");
            }
        }
        // 只用 confine 的类型、名字相近的函数、测试代码：不报
        for clean in [
            "use clairmap_platform::sandbox::confine::{ConfineError, SelfApplied, RootAccess};",
            "fn f(e: &clairmap_platform::sandbox::confine::ConfineError) {}",
            "fn first_line() {}\nfn f() { first_line(); }",
            "#[cfg(test)]\nmod tests {\n    fn t() { let _ = confine::first_line(); }\n}",
        ] {
            assert!(
                !flagged(
                    "crates/clairmap-core/src/infra/sandbox/worker.rs",
                    clean,
                    "R14"
                ),
                "{clean}"
            );
        }
    }

    /// 真实的工作区满足 R13、R14（R11 的真实工作区检查在 source_boundary_tests 里）。
    #[test]
    fn arc_005_r13_r14_the_real_workspace_satisfies_the_sandbox_rules() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 位于工作区根目录下");
        let mut errors = Vec::new();
        check_workspace(root, &mut errors).expect("扫描");
        let sandbox: Vec<_> = errors
            .iter()
            .filter(|error| error.contains("[R13]") || error.contains("[R14]"))
            .collect();
        assert!(sandbox.is_empty(), "{sandbox:#?}");
    }
}
