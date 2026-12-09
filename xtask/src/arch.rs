//! 架构检查（PLT-001、ARC-005、ARC-009、LOG-003、ARC-010、ADR-0026、ADR-0027、ADR-0028、ADR-0035）：
//! 适配层依赖、沙箱 worker 的禁止依赖（核心、数据库、加密、网络）、核心不依赖解析类 crate、解析不可信内容的 crate 只进 worker
//! （ADR-0035 D57 第 2 点）、分层规则、
//! 核心与平台 crate 的 `test-support` 特性只在开发依赖里启用、模块 store 子模块必须私有（R4）、unsafe 白名单，
//! 以及存储与审计规则（表前缀、rusqlite 位置、事务控制、Auditor 实现，见 `storage_rules.rs`）、
//! 工作区 lints 规则（见 `lints.rs`）与许可证策略（见 `licenses.rs`）。
//!
//! 依赖检查默认拒绝：工作区里的每个 crate 都必须先在 [`WORKSPACE_CRATES`] 登记角色（适配层、核心、契约、平台、
//! 工具），否则报错——新增的 `clairmap-mcp`、`clairmap-gui` 不会因为忘了登记而悄悄躲过适配层的依赖禁止表。
//! 改名时同步这里的 [`WORKSPACE_CRATES`] 与 [`LAYERS`]，以及 `storage_rules.rs` 的 `CORE_SRC`、`CONFIG_CONTRACT`
//! 与本文件的 [`UNSAFE_ALLOWED_FILES`]（找不到已登记的 crate 同样会报错）。

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde_json::Value;

use crate::scan::{line_at, scan_rust};

/// 工作区 crate 的角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// 适配层：只能经核心引擎的公开接口工作（PLT-001），受 [`ADAPTER_FORBIDDEN`] 约束。
    Adapter,
    /// 核心引擎。
    Core,
    /// 对外数据契约。
    Contracts,
    /// 平台接口（叶子）。
    Platform,
    /// 沙箱 worker：处理不可信输入的独立可执行文件，受 [`WORKER_FORBIDDEN`] 约束（ADR-0034 第 7 节）。
    Worker,
    /// 规则引擎（`clairmap-rules`，ADR-0039 D91）：纯函数库，依赖白名单是 [`RULES_ALLOWED`]，源码不得出现
    /// `std::fs`、`std::process`、`std::net` 与 `unsafe`（[`check_rules_sources`]）。
    Rules,
    /// 开发工具（xtask）。
    Tool,
}

/// 工作区里的全部 crate 与它们的角色。**默认拒绝**：`cargo metadata` 里出现不在此表的 crate 就报错，
/// 要求先在这里登记；表里登记了而工作区里找不到的也报错（改名时同步）。
/// 新增 mcp、gui、本地 API 等适配层时，以 `Role::Adapter` 加入此表。
const WORKSPACE_CRATES: &[(&str, Role)] = &[
    ("clairmap-cli", Role::Adapter),
    // 桌面界面（ADR-0040）：与 CLI 一样只经核心的公开接口工作
    ("clairmap-gui", Role::Adapter),
    ("clairmap-core", Role::Core),
    ("clairmap-contracts", Role::Contracts),
    ("clairmap-platform", Role::Platform),
    ("clairmap-rules", Role::Rules),
    ("clairmap-worker", Role::Worker),
    ("xtask", Role::Tool),
];

fn role_in(registry: &[(&str, Role)], name: &str) -> Option<Role> {
    registry
        .iter()
        .find(|(crate_name, _)| *crate_name == name)
        .map(|(_, role)| *role)
}

/// 适配层不得直接依赖的 crate：数据库、加密实现（PLT-001）与平台系统调用绑定（ADR-0026）。
/// 平台能力经 clairmap-platform 与 clairmap-core 的公开接口使用；加密只在 clairmap-core 的 infra 中（ADR-0025）。
const ADAPTER_FORBIDDEN: &[&str] = &[
    "rusqlite",
    "libsqlite3-sys",
    "sqlx",
    "chacha20poly1305",
    "chacha20",
    "poly1305",
    "aead",
    "aead-stream",
    "aes-gcm",
    "ring",
    "aws-lc-rs",
    "ed25519-dalek",
    "x25519-dalek",
    // 密钥派生、消息认证与哈希：确定性 ID、审计哈希链与密钥层级都在 clairmap-core 的 infra 与模块里（crypto.md）
    "hkdf",
    "hmac",
    "sha2",
    // 加密后端（ADR-0029）：SQLCipher 静态链接的 OpenSSL，由 rusqlite 在 infra/db 引入
    "openssl",
    "openssl-sys",
    // 记录 ID 与随机数：UUIDv7 由 infra 用自己的时钟与 getrandom 构造（ADR-0027 第 5 条），适配层不自己生成
    "uuid",
    "getrandom",
    "windows-sys",
    "windows",
    "libc",
];

/// 沙箱 worker 不得直接依赖的 crate（ADR-0034 第 7 节、规范第 7.1 节）：worker 处理不可信输入，
/// 拿不到也不该拿到项目库、密钥与网络。
///
/// - 核心与数据库：worker 只经协议从核心取数，不碰项目库；
/// - 加密：与 [`ADAPTER_FORBIDDEN`] 的加密部分一致（对称加密、签名与密钥协商、密钥派生与消息认证、OpenSSL），
///   **只有 `sha2` 除外**：容器类种类要在 `child` 帧里声明子文件的 SHA-256（规范第 8.5、8.7 节），
///   哈希不涉及任何密钥；
/// - 网络：HTTP 客户端与服务端、异步运行时与事件循环、套接字封装、TLS。网络隔离靠沙箱（N），
///   这张表只防有人把网络代码带进 worker（纯字符串的 `url`、`http` 类型库不在内：解析器可能要规范化文中的链接）。
const WORKER_FORBIDDEN: &[&str] = &[
    // 核心与数据库
    "clairmap-core",
    "rusqlite",
    "libsqlite3-sys",
    "sqlx",
    // 加密（同 ADAPTER_FORBIDDEN 的加密部分，sha2 除外）
    "chacha20poly1305",
    "chacha20",
    "poly1305",
    "aead",
    "aead-stream",
    "aes-gcm",
    "ring",
    "aws-lc-rs",
    "ed25519-dalek",
    "x25519-dalek",
    "hkdf",
    // `hmac` 不在这里：ZIP AES 与 Office 的加密文档要用它，但只能在 `kinds/container/` 下引用
    // （[`WORKER_CONTAINER_ONLY`] 与 [`check_container_crypto_placement`]，ADR-0036 D65、D66）。
    "openssl",
    "openssl-sys",
    // 网络
    "reqwest",
    "hyper",
    "hyper-util",
    "h2",
    "ureq",
    "curl",
    "curl-sys",
    "isahc",
    "surf",
    "attohttpc",
    "minreq",
    "tiny_http",
    "actix-web",
    "axum",
    "warp",
    "tokio",
    "async-std",
    "mio",
    "socket2",
    "native-tls",
    "rustls",
];

/// 核心不得依赖的解析类 crate（红线 2、SBX-001、ADR-0034）：压缩包、XML、PDF、Office、图片、邮件的解析与解压只在沙箱
/// worker 里做。核心一旦依赖它们，就有了在核心进程里展开不可信文件的现成手段。`clairmap-core` 目前没有依赖其中任何一个。
///
/// 不在表里的：通用压缩（`zstd`、`brotli`、`lz4_flex`，核心将来可能用来压缩自己的数据），文本转码 `encoding_rs`
/// （核心本来就要，位置由 R12 管），JSON 与 TOML（契约与配置）。魔数嗅探的 crate 由 `deny.toml` 的 `[bans]` 在全工作区禁用。
const CORE_FORBIDDEN_PARSERS: &[&str] = &[
    // 压缩包与解压
    "zip",
    "flate2",
    "tar",
    "bzip2",
    "xz2",
    "lzma-rs",
    "sevenz-rust",
    "sevenz-rust2",
    "unrar",
    "compress-tools",
    // XML 与 HTML
    "quick-xml",
    "roxmltree",
    "xml-rs",
    "xmltree",
    "minidom",
    "html5ever",
    "scraper",
    "lol_html",
    // PDF
    "lopdf",
    "pdf",
    "pdf-extract",
    "pdfium-render",
    "hayro",
    "hayro-interpret",
    "hayro-syntax",
    // Office 与 OLE 复合文档
    "calamine",
    "docx-rs",
    "cfb",
    "msg_parser",
    // 图片
    "image",
    "png",
    "jpeg-decoder",
    "zune-jpeg",
    "gif",
    "tiff",
    // 邮件
    "mailparse",
    "mail-parser",
];

/// 解析不可信内容用的 crate（ADR-0035 D57 第 2 点）：**只能出现在 `clairmap-worker` 的依赖里**，任何别的工作区 crate
/// （核心、适配层、契约、平台）都不得依赖——不可信内容只在沙箱里解析（红线 2）。这是一张登记表：轨道给 worker 加解析依赖时
/// 往表里加一项，规则自动把它挡在其他 crate 之外；表里的 crate 必须在 worker 里真的被用到才有意义，所以另有一条测试要求
/// 每一项都是 worker 现有的依赖或将来可能加的（见 `arc_010_the_worker_only_parser_registry_is_well_formed`）。
///
/// 与 [`CORE_FORBIDDEN_PARSERS`] 的关系：那张表是核心的禁止表（压缩包、XML、PDF、Office、图片、邮件的解析库），这张表是
/// “解析器 crate 的允许位置”——范围更窄也更明确，带登记性质。两张表都报错时以这张表的说明为准（它说清楚了该放哪里）。
const WORKER_ONLY_PARSERS: &[&str] = &[
    // csv / tsv（clairmap.table，轨道 T3）
    "csv",
    "csv-core",
    // XML（clairmap.config 的 xml 与 plist，轨道 T2）
    "quick-xml",
    // YAML（clairmap.config，轨道 T2 选定 saphyr-parser：no_std、只带 arraydeque 与 thiserror 两个传递依赖）
    "saphyr-parser",
    // toml：带位置信息的 toml_edit（clairmap.config，轨道 T2）。配置文件解析用的 `toml` 不在这里——契约、核心与 xtask 本来就用它读 config.toml，
    // 那是程序自己的配置，不是不可信内容。
    "toml_edit",
    // 切片 5 的容器解析候选（ADR-0036 D65、D66、D70；第一波到第三波按需加进 clairmap-worker 的依赖，先在这里占位）：
    "zip",          // zip、docx 外壳、apk 等 ZIP 容器（clairmap.archive / workbook / app）
    "sevenz-rust2", // 7z
    "tar",          // tar
    "flate2",       // gzip / zip 的 deflate
    "bzip2",        // bzip2
    "xz2",          // xz
    // 切片 5 轨道 A1 实际接入的纯 Rust 解压与解码：xz / ZIP 的 lzma 用 lzma-rust2（worker 直接依赖，没有 getrandom），
    // 7z 的 PPMd 用 ppmd-rust（xz2 只作为候选名留在这里）。
    "lzma-rust2",
    "ppmd-rust",
    "calamine", // xlsx / xls（clairmap.workbook）
    "cfb",      // OLE 复合文档（xls、msg、加密 Office）
    "plist",    // mobileprovision 里的 plist
    "goblin",   // PE / ELF 元数据（识别用）
    "evtx",     // Windows 事件日志（clairmap.evtx）
    // X.509 证书、CSR 与 CRL 的 ASN.1 解析（clairmap.keys，ADR-0036 D66 第 4 点；轨道 K）。
    // 它的传递依赖 asn1-rs、der-parser、nom、oid-registry、rusticata-macros 等都是宽松许可证，没有 C 库；
    // 默认特性为空，不引入 ring、不验签。base64 不登记：核心里本来就用它（不是解析不可信内容的专用 crate）。
    "x509-parser",
    // 邮件与 HTML（clairmap.mail、clairmap.html，ADR-0036 D66 第 2、3 点；轨道 M）：mailparse 解析 MIME（RFC 2047/2231、
    // base64 / quoted-printable），html5ever 只用分词器。都是纯 Rust、宽松许可证，没有 C 依赖与取系统随机数的 crate。
    // cfb（msg 的 OLE 复合文档）已在上面的容器解析候选中登记。
    "mailparse",
    "html5ever",
    // drawio 压缩页的 URL 解码（clairmap.drawio，轨道 G）。
    "percent-encoding",
    // 图片解码、元数据、二维码与 OCR 推理（clairmap.image，ADR-0037 D72、D76；切片 6）。都是纯 Rust、宽松许可证，没有 C 库；
    // image 只开 png、jpeg、gif、bmp、webp 与 tiff 的解码特性，下面的格式 crate 是它的解码后端。
    "image",
    "png",
    "zune-jpeg",
    "gif",
    "image-webp",
    "tiff",
    "kamadak-exif",
    "rqrr",
    "rten",
    // PDF 的解析、内容流解释与渲染（clairmap.pdf，ADR-0038 D81 第 4 点、取舍 S2；切片 7）。Apache-2.0 OR MIT、纯 Rust、
    // 不起线程；版本在工作区里用 `=` 锁定，只在 worker 的 `kinds/pdf/engine.rs` 里使用。
    "hayro",
    "hayro-interpret",
    "hayro-syntax",
    // YARA 分类（clairmap.yara，ADR-0039 D92；裁决 V1 的落点 B），切片 8。boreal 1.4.0 是 MIT OR Apache-2.0 的纯 Rust 解释执行
    // 引擎：不生成代码、不起线程、没有 C 依赖；版本用 `=` 锁定，关掉缺省特性（不开任何模块），只在 worker 的 `kinds/yara/` 里用。
    // 它的依赖 boreal-parser 解析规则源码，一并登记；核心永不链接 YARA 引擎（D92 第 1 点）。
    "boreal",
    "boreal-parser",
];

/// 规则引擎（`clairmap-rules`）允许依赖的 crate（ADR-0039 D91 第 1 点）：只有契约、正则与字面量自动机、哈希、base64、
/// 序列化与 TOML、IDN。名单之外的任何依赖（包括构建依赖）都报错——默认拒绝：它不做 I/O、不起进程、不碰数据库、密钥与网络。
const RULES_ALLOWED: &[&str] = &[
    "clairmap-contracts",
    "regex",
    // 规则正则的编译引擎：`regex` 内部就是它（同一份 0.4.x），规则引擎从解析好的 HIR 编译并读编译结果的 memory_usage（V6）。
    "regex-automata",
    "regex-syntax",
    "aho-corasick",
    "sha2",
    "sha3",
    "base64",
    "serde",
    "serde_json",
    "toml",
    "idna",
    "idna_adapter",
];

/// 规则引擎的源码目录（相对工作区根，`/` 分隔）。
const RULES_SRC: &str = "crates/clairmap-rules/src/";

/// 规则引擎源码里不得出现的东西：`std::fs`、`std::process`、`std::net`（含 `use std::{fs, …}` 分组导入）与 `unsafe`
/// （`#![forbid(unsafe_code)]` 本身除外）。
const RULES_FORBIDDEN_SOURCE: &[(&str, &str)] = &[
    (r"\bstd\s*::\s*fs\b", "std::fs"),
    (r"\bstd\s*::\s*process\b", "std::process"),
    (r"\bstd\s*::\s*net\b", "std::net"),
    (
        r"\buse\s+std\s*::\s*\{[^}]*\b(?:fs|process|net)\b",
        "use std::{…fs|process|net…}",
    ),
    (r"\bunsafe\b", "unsafe"),
];

/// 只能在容器解析器里使用的解密与 KDF crate（ADR-0036 D65、D66）：ZIP AES 与传统加密的校验、Office 的 AES 加密文档、
/// 7z 的 AES-256，都要 AES 分组、CBC / CTR 模式、PBKDF2 与 HMAC-SHA1。worker 的其余部分（`kinds/text`、`session`、
/// `frame` 等）只处理明文与 IR，不得引用它们；`kinds/container/` 下的测试代码可以用。
///
/// 与 [`WORKER_FORBIDDEN`] 的关系：这些 crate 原先要么整表禁止（`hmac`，会误伤容器解析），要么没有登记。现在统一为
/// “依赖可以有，`use` 只许在 [`CONTAINER_PARSER_DIR`] 下”，由 [`check_container_crypto_placement`] 扫描源码把关。
/// 密码学只用成熟实现，不自造构造（SEC-004、红线 4）。
const WORKER_CONTAINER_ONLY: &[&str] = &["aes", "cbc", "ctr", "pbkdf2", "hmac", "sha1"];

/// 容器解析器的源码目录（相对工作区根）：[`WORKER_CONTAINER_ONLY`] 里的 crate 只许在这里 `use`。
const CONTAINER_PARSER_DIR: &str = "crates/clairmap-worker/src/kinds/container/";

/// `use` 了 [`WORKER_CONTAINER_ONLY`] 里某个 crate 的行（行首的 `use`、可带可见性；路径第一段是 crate 名）。
/// `{}` 由 [`WORKER_CONTAINER_ONLY`] 填进来，表与规则只有一处。
const CONTAINER_ONLY_USE: &str = r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?use\s+(?:::)?(?:{})\b";

/// 只供测试的特性。核心 crate 的放开只给测试用的公开接口（`Engine::without_clairmap_env`、`CommandSpec::sample`、
/// `test_support`）；平台 crate 的放开固定文件系统判定的测试挂钩（`volume::test_hooks`）。
/// 只能在开发依赖里启用（平台 crate 的另外可以由核心 crate 自己的同名特性转开），所以发布构建里没有这些接口
/// （[`check_test_support`]，PLT-001、ARC-013）。
const TEST_SUPPORT_FEATURE: &str = "test-support";

/// 分层规则：左侧 crate 不得依赖右侧任一 crate。
const LAYERS: &[(&str, &[&str])] = &[
    (
        "clairmap-contracts",
        &["clairmap-core", "clairmap-cli", "clairmap-gui"],
    ),
    // 核心不认识任何适配层，也不依赖界面框架（PLT-001）。
    (
        "clairmap-core",
        &[
            "clairmap-cli",
            "clairmap-gui",
            "clap",
            "tauri",
            "wry",
            "rfd",
        ],
    ),
    // 适配层之间互不依赖：共用的东西放在核心的命令注册表里（ARC-007）。
    ("clairmap-cli", &["clairmap-gui", "tauri", "wry", "rfd"]),
    ("clairmap-gui", &["clairmap-cli", "clap"]),
    // 平台 crate 是叶子：被 clairmap-core 与沙箱 worker 使用，自己不依赖任何业务 crate（ADR-0026）。
    (
        "clairmap-platform",
        &[
            "clairmap-core",
            "clairmap-contracts",
            "clairmap-cli",
            "clairmap-gui",
        ],
    ),
    // 规则引擎也是叶子：只依赖契约（依赖白名单见 [`RULES_ALLOWED`]），核心、适配层、平台与 worker 都不依赖它
    // （ADR-0039 D91 第 1 点）。
    (
        "clairmap-rules",
        &[
            "clairmap-core",
            "clairmap-cli",
            "clairmap-platform",
            "clairmap-worker",
        ],
    ),
    // 沙箱 worker 只依赖契约与平台 crate（规范第 7.1 节）。
    (
        "clairmap-worker",
        &["clairmap-core", "clairmap-cli", "clairmap-gui"],
    ),
];

/// 允许放开 `unsafe_code` 的文件（相对工作区根，用 `/` 分隔）：全部平台 unsafe 集中在平台 crate 的这几个文件
/// （ADR-0026；沙箱的启动与 worker 自施加，ADR-0034 第 7 节）。worker 里唯一的例外是 RAR 的 FFI 镜像
/// （只有 `extern "C"` 声明与最薄的调用包装；UnRAR 是 C++ 库，ADR-0036 D65 第 4 点），同目录的其他文件与
/// worker 的其他文件照旧不许。
const UNSAFE_ALLOWED_FILES: &[&str] = &[
    "crates/clairmap-platform/src/win.rs",
    "crates/clairmap-platform/src/unix.rs",
    "crates/clairmap-platform/src/sandbox_win.rs",
    "crates/clairmap-platform/src/sandbox_unix.rs",
    "crates/clairmap-worker/src/kinds/container/rar/ffi.rs",
];

/// 放开 unsafe 的写法：`allow(unsafe_code)`、`#![allow(dead_code, unsafe_code)]`、`expect(unsafe_code)`，
/// 括号内可以换行。
const UNSAFE_ALLOW: &str = r"\b(?:allow|expect)\s*\([^)]*\bunsafe_code\b";

/// 公开 store 子模块或再导出它的写法：`pub mod store`、`pub(crate) mod store`、`pub use store::X`、
/// `pub use self::store::{…}`（`use` 的路径里任一段是 `store` 即算，可以跨行）。ARC-005 的 R4。
const PUBLIC_STORE: &str = r"^[ \t]*pub(?:\([^)]*\))?\s+(?:mod\s+store\b|use\s+[^;]*?\bstore\b)";

/// 运行全部架构检查。
pub fn run(root: &Path) -> Result<()> {
    let mut errors = Vec::new();
    check_dependencies(root, &mut errors)?;
    check_store_privacy(root, &mut errors)?;
    check_container_crypto_placement(root, &mut errors)?;
    check_rules_sources(root, &mut errors)?;
    check_unsafe_allowlist(root, &mut errors)?;
    crate::storage_rules::check_workspace(root, &mut errors)?;
    crate::lints::check_workspace(root, &mut errors)?;
    crate::licenses::check_workspace(root, &mut errors)?;
    if errors.is_empty() {
        println!("架构检查通过");
        return Ok(());
    }
    for error in &errors {
        eprintln!("  - {error}");
    }
    bail!("架构检查发现 {} 个问题", errors.len())
}

fn check_dependencies(root: &Path, errors: &mut Vec<String>) -> Result<()> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(root)
        .output()
        .context("运行 cargo metadata 失败")?;
    if !output.status.success() {
        bail!(
            "cargo metadata 失败：{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let metadata: Value =
        serde_json::from_slice(&output.stdout).context("解析 cargo metadata 的输出失败")?;
    check_metadata(&metadata, errors)
}

fn check_metadata(metadata: &Value, errors: &mut Vec<String>) -> Result<()> {
    check_metadata_with(metadata, WORKSPACE_CRATES, errors)
}

/// 检查 `cargo metadata --no-deps` 的输出（工作区成员及其依赖）：每个成员都已在 `registry` 登记，
/// 已登记的成员都在，依赖符合各角色的规则。解析与规则分开，所以不需要真实的工作区就能测试。
fn check_metadata_with(
    metadata: &Value,
    registry: &[(&str, Role)],
    errors: &mut Vec<String>,
) -> Result<()> {
    let packages = metadata["packages"]
        .as_array()
        .context("cargo metadata 的输出缺少 packages")?;
    let mut names = HashSet::new();
    for package in packages {
        let name = package["name"]
            .as_str()
            .context("cargo metadata 的 packages 里有没有 name 的条目")?;
        names.insert(name);
        if role_in(registry, name).is_none() {
            errors.push(format!(
                "工作区 crate `{name}` 没有登记：请先在 xtask/src/arch.rs 的 WORKSPACE_CRATES 登记为适配层、核心、契约、平台、\
                 沙箱 worker、工具之一，依赖规则才会检查它（PLT-001、ARC-005）"
            ));
        }
        // 含条件依赖（`cfg(windows)`、`cfg(unix)`）：规则对所有平台一视同仁，开发机上也能发现。
        let dependencies: Vec<&str> = package["dependencies"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter(|dependency| dependency["kind"].as_str() != Some("dev"))
                    .filter_map(|dependency| dependency["name"].as_str())
                    .collect()
            })
            .unwrap_or_default();
        check_package_dependencies_with(registry, name, &dependencies, errors);
        let crate_of = |wanted: Role| {
            registry
                .iter()
                .find(|(_, role)| *role == wanted)
                .map(|(crate_name, _)| *crate_name)
        };
        if let Some(core) = crate_of(Role::Core) {
            check_test_support(package, name, core, None, errors);
            // 平台 crate 的测试挂钩：核心 crate 自己的 test-support 可以转开它（核心的测试接口经它固定文件系统判定）。
            if let Some(platform) = crate_of(Role::Platform) {
                check_test_support(package, name, platform, Some(core), errors);
            }
        }
    }
    for (required, _) in registry {
        if !names.contains(required) {
            errors.push(format!(
                "工作区里找不到已登记的 crate `{required}`：若它改名或移除了，请同步 xtask/src/arch.rs 的 WORKSPACE_CRATES 与 LAYERS，\
                 以及 xtask/src/storage_rules.rs 的 CORE_SRC、CONFIG_CONTRACT（PLT-001、ARC-005）"
            ));
        }
    }
    Ok(())
}

/// `guarded`（核心或平台 crate）的 [`TEST_SUPPORT_FEATURE`] 只能在开发依赖里启用。以下三种写法都会让它进入发布构建，一律报错：
///
/// - 在普通依赖或构建依赖里启用（`clairmap-core = { …, features = ["test-support"] }` 写在 `[dependencies]` 里）；
/// - `guarded` 自己的其他特性（含 `default`）转开它；
/// - 别的 crate 的特性转开它（`foo = ["clairmap-core/test-support"]`，`--features foo` 就把它带进了非测试构建）。
///
/// 唯一的例外是 `forwarder`（给平台 crate 时是核心 crate）自己的 [`TEST_SUPPORT_FEATURE`]：它本身只在开发依赖里启用，
/// 转开 `guarded` 的同名特性不会把它带进发布构建。
fn check_test_support(
    package: &Value,
    name: &str,
    guarded: &str,
    forwarder: Option<&str>,
    errors: &mut Vec<String>,
) {
    let lists = |value: &Value, wanted: &dyn Fn(&str) -> bool| {
        value
            .as_array()
            .is_some_and(|items| items.iter().filter_map(Value::as_str).any(wanted))
    };
    for dependency in package["dependencies"].as_array().into_iter().flatten() {
        if dependency["name"].as_str() != Some(guarded)
            || dependency["kind"].as_str() == Some("dev")
        {
            continue;
        }
        if lists(&dependency["features"], &|feature| {
            feature == TEST_SUPPORT_FEATURE
        }) {
            errors.push(format!(
                "{name} 在非开发依赖里启用了 {guarded} 的 {TEST_SUPPORT_FEATURE} 特性：它只供测试，只能写在 [dev-dependencies] 里，\
                 否则只给测试用的接口会进入发布构建（PLT-001）"
            ));
        }
    }
    for (feature, enables) in package["features"].as_object().into_iter().flatten() {
        let turns_on = if name == guarded {
            feature != TEST_SUPPORT_FEATURE && lists(enables, &|item| item == TEST_SUPPORT_FEATURE)
        } else if forwarder == Some(name) && feature == TEST_SUPPORT_FEATURE {
            false
        } else {
            lists(enables, &|item| {
                item == format!("{guarded}/{TEST_SUPPORT_FEATURE}")
                    || item == format!("{guarded}?/{TEST_SUPPORT_FEATURE}")
            })
        };
        if turns_on {
            errors.push(format!(
                "{name} 的特性 {feature} 转开了 {guarded} 的 {TEST_SUPPORT_FEATURE}：它只供测试，只能在 [dev-dependencies] 里直接启用（PLT-001）"
            ));
        }
    }
}

/// 单个 crate 的依赖规则：适配层禁止表与分层规则（按真实的登记表）。
#[cfg(test)]
fn check_package_dependencies(name: &str, dependencies: &[&str], errors: &mut Vec<String>) {
    check_package_dependencies_with(WORKSPACE_CRATES, name, dependencies, errors);
}

fn check_package_dependencies_with(
    registry: &[(&str, Role)],
    name: &str,
    dependencies: &[&str],
    errors: &mut Vec<String>,
) {
    match role_in(registry, name) {
        Some(Role::Adapter) => {
            for forbidden in ADAPTER_FORBIDDEN {
                if dependencies.contains(forbidden) {
                    errors.push(format!(
                        "适配层 {name} 直接依赖了 {forbidden}，应改为经 clairmap-core 调用（PLT-001、ADR-0026）"
                    ));
                }
            }
        }
        Some(Role::Worker) => {
            for forbidden in WORKER_FORBIDDEN {
                if dependencies.contains(forbidden) {
                    errors.push(format!(
                        "沙箱 worker {name} 不得依赖 {forbidden}：worker 处理不可信输入，不碰核心、数据库、密钥与网络，\
                         只经协议与核心交换数据（ARC-005、ADR-0034 第 7 节）"
                    ));
                }
            }
        }
        Some(Role::Core) => {
            for forbidden in CORE_FORBIDDEN_PARSERS {
                if dependencies.contains(forbidden) {
                    errors.push(format!(
                        "核心 {name} 不得依赖解析类 crate {forbidden}：压缩包、XML、PDF、Office、图片、邮件的解析与解压只在沙箱 worker 里做\
                         （红线 2、ARC-005、ADR-0034）"
                    ));
                }
            }
        }
        Some(Role::Rules) => {
            for dependency in dependencies {
                if !RULES_ALLOWED.contains(dependency) {
                    errors.push(format!(
                        "规则引擎 {name} 依赖了 {dependency}：它只允许依赖 {}（纯函数库，不做 I/O、不起进程、不碰数据库、密钥与网络；\
                         ADR-0039 D91 第 1 点）",
                        RULES_ALLOWED.join("、")
                    ));
                }
            }
        }
        Some(Role::Contracts | Role::Platform | Role::Tool) | None => {}
    }
    // 规则引擎只在核心里跑（`modules::extract`）与 xtask 的评测里链接：适配层经核心的公开接口使用，沙箱 worker 不碰它。
    if matches!(role_in(registry, name), Some(Role::Adapter | Role::Worker))
        && dependencies.contains(&"clairmap-rules")
    {
        errors.push(format!(
            "{name} 不得依赖 clairmap-rules：规则引擎只在 clairmap-core 的 modules/extract 里使用（适配层经核心的公开接口，\
             沙箱 worker 只依赖契约与平台 crate；ADR-0039 D91 第 1 点）"
        ));
    }
    for (layer, forbidden_list) in LAYERS {
        if *layer != name {
            continue;
        }
        for forbidden in *forbidden_list {
            if dependencies.contains(forbidden) {
                errors.push(format!("{name} 不得依赖 {forbidden}（分层规则）"));
            }
        }
    }
    // 解析不可信内容用的 crate 只进 worker（ADR-0035 D57 第 2 点）：其他任何角色（含未登记的 crate）都不得依赖。
    if role_in(registry, name) != Some(Role::Worker) {
        for parser in WORKER_ONLY_PARSERS {
            if dependencies.contains(parser) {
                errors.push(format!(
                    "{name} 不得依赖解析类 crate {parser}：解析不可信内容的 crate 只能出现在 clairmap-worker 的依赖里\
                     （它只在沙箱里运行，不进核心与适配层；ADR-0035 D57 第 2 点，登记表见 xtask/src/arch.rs 的 WORKER_ONLY_PARSERS）"
                ));
            }
        }
    }
}

/// 公开 store 子模块或再导出它的行号（从 1 起）。先抹掉注释与字符串，注释里的示例不算。
fn public_store_lines(text: &str) -> Vec<usize> {
    let skeleton = scan_rust(text).skeleton;
    let public_store = Regex::new(&format!("(?m){PUBLIC_STORE}")).expect("正则有效");
    public_store
        .find_iter(&skeleton)
        .map(|found| line_at(&skeleton, found.start()))
        .collect()
}

fn check_store_privacy(root: &Path, errors: &mut Vec<String>) -> Result<()> {
    let mut files = Vec::new();
    crate::collect_files(&root.join("crates"), "rs", &mut files)?;
    for file in files {
        let text =
            fs::read_to_string(&file).with_context(|| format!("读取 {} 失败", file.display()))?;
        let relative = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        for line in public_store_lines(&text) {
            errors.push(format!(
                "{relative}:{line} [R4] 公开了模块的 store 子模块或再导出了它，存储实现必须私有（ARC-005）"
            ));
        }
    }
    Ok(())
}

/// [`WORKER_CONTAINER_ONLY`] 里的解密与 KDF crate 只许在 [`CONTAINER_PARSER_DIR`] 下被 `use`（ADR-0036 D65、D66、
/// ARC-010）：worker 的其余部分处理明文与 IR，出现这些依赖说明解密代码长到了不该在的地方。
fn check_container_crypto_placement(root: &Path, errors: &mut Vec<String>) -> Result<()> {
    let mut files = Vec::new();
    crate::collect_files(&root.join("crates/clairmap-worker/src"), "rs", &mut files)?;
    let pattern = Regex::new(&CONTAINER_ONLY_USE.replace("{}", &WORKER_CONTAINER_ONLY.join("|")))
        .expect("正则有效");
    for file in files {
        let relative = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        if relative.starts_with(CONTAINER_PARSER_DIR) {
            continue;
        }
        let text =
            fs::read_to_string(&file).with_context(|| format!("读取 {} 失败", file.display()))?;
        // 注释里的示例不算：只看去掉注释与字符串之后的骨架
        let skeleton = scan_rust(&text).skeleton;
        for found in pattern.find_iter(&skeleton) {
            let line = line_at(&skeleton, found.start());
            errors.push(format!(
                "{relative}:{line} [ARC-010] 解密与 KDF crate 只允许在 {CONTAINER_PARSER_DIR} 下使用（ADR-0036 D65、D66）；\
                 这条路径不得 `use` 它们"
            ));
        }
    }
    Ok(())
}

/// 规则引擎的源码检查（ADR-0039 D91 第 1 点）：`crates/clairmap-rules/src/**` 不得出现 `std::fs`、`std::process`、`std::net`
/// 与 `unsafe`（`#![forbid(unsafe_code)]` 本身除外）。注释与字符串里的写法不算（只看骨架）。目录不存在时什么也不做
/// （最小工作区的单元测试里没有这个 crate）。
fn check_rules_sources(root: &Path, errors: &mut Vec<String>) -> Result<()> {
    let dir = root.join(RULES_SRC);
    if !dir.is_dir() {
        return Ok(());
    }
    let mut files = Vec::new();
    crate::collect_files(&dir, "rs", &mut files)?;
    let patterns: Vec<(Regex, &str)> = RULES_FORBIDDEN_SOURCE
        .iter()
        .map(|(pattern, what)| (Regex::new(pattern).expect("正则有效"), *what))
        .collect();
    for file in files {
        let relative = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let text =
            fs::read_to_string(&file).with_context(|| format!("读取 {} 失败", file.display()))?;
        let skeleton = scan_rust(&text).skeleton.replace("forbid(unsafe_code)", "");
        for (pattern, what) in &patterns {
            for found in pattern.find_iter(&skeleton) {
                errors.push(format!(
                    "{relative}:{} [ARC-005] 规则引擎的源码里不得出现 {what}：它不做 I/O、不起进程、不碰网络，也不用 unsafe\
                     （`#![forbid(unsafe_code)]` 之外再做文本检查；ADR-0039 D91 第 1 点）",
                    line_at(&skeleton, found.start())
                ));
            }
        }
    }
    Ok(())
}

/// unsafe 白名单：`crates/` 下除 [`UNSAFE_ALLOWED_FILES`] 之外的任何文件都不得放开 `unsafe_code`。
/// 工作区的 `unsafe_code = "deny"` 对其余代码照常生效（ADR-0026）。
fn check_unsafe_allowlist(root: &Path, errors: &mut Vec<String>) -> Result<()> {
    let mut files = Vec::new();
    crate::collect_files(&root.join("crates"), "rs", &mut files)?;
    for file in files {
        let relative = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        if UNSAFE_ALLOWED_FILES.contains(&relative.as_str()) {
            continue;
        }
        let text =
            fs::read_to_string(&file).with_context(|| format!("读取 {} 失败", file.display()))?;
        for line in unsafe_allow_lines(&text) {
            errors.push(format!(
                "{relative}:{line} 放开了 unsafe_code；unsafe 只允许出现在 {}（ADR-0026；\
                 worker 的例外见 ADR-0036 D65 第 4 点）",
                UNSAFE_ALLOWED_FILES.join("、")
            ));
        }
    }
    Ok(())
}

/// 找出文本中放开 `unsafe_code` 的位置（行号，从 1 起）。
///
/// 整行注释先抹掉（保留换行以保持行号），其余一律计入：宁可把行尾注释里的写法误报，也不漏报。
fn unsafe_allow_lines(text: &str) -> Vec<usize> {
    let allow = Regex::new(UNSAFE_ALLOW).expect("正则有效");
    let cleaned: String = text
        .split_inclusive('\n')
        .map(|line| {
            if line.trim_start().starts_with("//") {
                "\n"
            } else {
                line
            }
        })
        .collect();
    allow
        .find_iter(&cleaned)
        .map(|found| cleaned[..found.start()].matches('\n').count() + 1)
        .collect()
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    use serde_json::{Value, json};

    use super::{
        ADAPTER_FORBIDDEN, CONTAINER_PARSER_DIR, CORE_FORBIDDEN_PARSERS, LAYERS, PUBLIC_STORE,
        RULES_ALLOWED, Role, UNSAFE_ALLOWED_FILES, WORKER_CONTAINER_ONLY, WORKER_FORBIDDEN,
        WORKER_ONLY_PARSERS, WORKSPACE_CRATES, check_container_crypto_placement,
        check_dependencies, check_metadata, check_metadata_with, check_package_dependencies,
        check_rules_sources, check_store_privacy, public_store_lines, unsafe_allow_lines,
    };

    fn dependency_errors(name: &str, dependencies: &[&str]) -> Vec<String> {
        let mut errors = Vec::new();
        check_package_dependencies(name, dependencies, &mut errors);
        errors
    }

    #[test]
    fn arc_005_public_store_modules_are_detected() {
        let public_store = Regex::new(PUBLIC_STORE).expect("正则有效");
        assert!(public_store.is_match("pub mod store;"));
        assert!(public_store.is_match("    pub(crate) mod store {"));
        assert!(!public_store.is_match("mod store;"));
        assert!(!public_store.is_match("pub mod storefront;"));
        assert!(!public_store.is_match("pub use storefront::Thing;"));
        assert!(!public_store.is_match("use store::Thing;"));
    }

    #[test]
    fn arc_005_public_store_reexports_are_detected() {
        let public = [
            "pub mod store;",
            "pub(crate) mod store {}",
            "pub(super) mod store;",
            "pub use store::Thing;",
            "pub use self::store::{A, B};",
            "pub(crate) use store::*;",
            "pub use crate::modules::audit::store::SqlAuditor;",
            "pub use crate::modules::audit::{Auditor, store};",
            "pub use crate::modules::audit::{\n    Auditor,\n    store::SqlAuditor,\n};",
            "fn f() {}\n\n    pub  mod  store ;",
        ];
        for text in public {
            assert!(!public_store_lines(text).is_empty(), "应命中：{text:?}");
        }
        assert_eq!(public_store_lines("fn a() {}\n\npub use store::X;\n"), [3]);
    }

    #[test]
    fn arc_005_private_store_and_mentions_are_not_public_store() {
        let private = [
            "mod store;",
            "pub(self) fn store() {}",
            "use store::Thing;",
            "use self::store::{A, B};",
            "pub mod storefront;",
            "pub use storefront::Thing;",
            "pub use crate::vault::store_kind::Kind;",
            "// pub mod store;",
            "//! 禁止写 `pub use store::X`",
            "/* pub mod store; */",
            "const S: &str = \"pub mod store;\";",
            "pub struct Store;\npub fn open() -> Store { Store }",
        ];
        for text in private {
            assert!(public_store_lines(text).is_empty(), "不应命中：{text:?}");
        }
    }

    #[test]
    fn arc_005_store_privacy_scan_reports_file_and_line() {
        let root =
            std::env::temp_dir().join(format!("clairmap-xtask-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |relative: &str, text: &str| {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
            std::fs::write(path, text).expect("写文件");
        };
        write(
            "crates/clairmap-core/src/modules/note/mod.rs",
            "mod store;\npub use store::Thing;\n",
        );
        write(
            "crates/clairmap-core/src/modules/audit/mod.rs",
            "mod store;\n// pub mod store;\npub use crate::x::Y;\n",
        );

        let mut errors = Vec::new();
        check_store_privacy(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert!(
            errors[0].starts_with("crates/clairmap-core/src/modules/note/mod.rs:2 [R4]"),
            "{errors:#?}"
        );
    }

    #[test]
    fn plt_001_adapters_may_not_depend_on_key_derivation_hashing_or_openssl() {
        for forbidden in ["hkdf", "hmac", "sha2", "openssl", "openssl-sys"] {
            assert!(
                ADAPTER_FORBIDDEN.contains(&forbidden),
                "{forbidden} 应在适配层禁止表中"
            );
            let errors = dependency_errors("clairmap-cli", &["clairmap-core", forbidden]);
            assert_eq!(errors.len(), 1, "{forbidden}：{errors:?}");
            assert!(errors[0].contains(forbidden) && errors[0].contains("clairmap-cli"));
            // clairmap-core 自己可以用
            assert!(dependency_errors("clairmap-core", &[forbidden]).is_empty());
        }
        // 原有的数据库与加密依赖仍然禁止
        for forbidden in [
            "rusqlite",
            "ed25519-dalek",
            "x25519-dalek",
            "chacha20poly1305",
        ] {
            assert!(ADAPTER_FORBIDDEN.contains(&forbidden), "{forbidden}");
        }
    }

    #[test]
    fn arc_005_platform_crate_is_a_leaf_that_may_use_only_system_bindings() {
        for forbidden in ["clairmap-core", "clairmap-contracts", "clairmap-cli"] {
            let errors = dependency_errors("clairmap-platform", &[forbidden]);
            assert_eq!(errors.len(), 1, "{forbidden}：{errors:?}");
            assert!(errors[0].contains(forbidden));
        }
        // 叶子 crate 自己的依赖：windows-sys 与 libc 都允许（它们只对适配层禁止）。
        assert!(dependency_errors("clairmap-platform", &["windows-sys", "libc"]).is_empty());
        // 其他层可以使用平台 crate。
        assert!(
            dependency_errors(
                "clairmap-core",
                &["clairmap-platform", "clairmap-contracts"]
            )
            .is_empty()
        );
        assert!(
            dependency_errors("clairmap-cli", &["clairmap-core", "clairmap-platform"]).is_empty()
        );
        // 规则表确实登记了平台 crate。
        assert!(
            LAYERS
                .iter()
                .any(|(layer, _)| *layer == "clairmap-platform")
        );
    }

    #[test]
    fn plt_001_adapters_may_not_use_system_bindings_or_crypto_primitives() {
        for forbidden in [
            "windows-sys",
            "windows",
            "libc",
            "aead-stream",
            "aead",
            "chacha20",
            "chacha20poly1305",
            "poly1305",
        ] {
            assert!(
                ADAPTER_FORBIDDEN.contains(&forbidden),
                "{forbidden} 应在适配层禁止表中"
            );
            let errors = dependency_errors("clairmap-cli", &["clairmap-core", forbidden]);
            assert_eq!(errors.len(), 1, "{forbidden}：{errors:?}");
            assert!(errors[0].contains(forbidden) && errors[0].contains("clairmap-cli"));
        }
        assert!(
            dependency_errors("clairmap-cli", &["clairmap-core", "clap", "serde_json"]).is_empty()
        );
        // 非适配层（如 clairmap-core、clairmap-platform）不受这张表约束。
        assert!(dependency_errors("clairmap-core", &["libc", "chacha20poly1305"]).is_empty());
    }

    #[test]
    fn arc_005_unsafe_allow_is_found_in_every_spelling() {
        let cases = [
            "#![allow(unsafe_code)]",
            "#[allow(unsafe_code)]\nfn f() {}",
            "#![allow(dead_code, unsafe_code)]",
            "#[allow(\n    unsafe_code,\n)]",
            "#[expect(unsafe_code)]",
            "#[cfg_attr(test, allow(unsafe_code))]",
            "  allow ( unsafe_code )",
            "let x = 1; // 行尾注释不抹掉\n#![allow(unsafe_code)]",
        ];
        for case in cases {
            assert!(!unsafe_allow_lines(case).is_empty(), "应命中：{case:?}");
        }
    }

    #[test]
    fn arc_005_unsafe_allow_ignores_comments_and_unrelated_code() {
        let clean = [
            "// allow(unsafe_code) 只能出现在 win.rs 与 unix.rs",
            "    /// 不得出现 #![allow(unsafe_code)]",
            "//! 文档里提到 allow(unsafe_code)",
            "#![allow(dead_code)]",
            "#[allow(clippy::zombie_processes)]",
            "#![deny(unsafe_code)]",
            "#![forbid(unsafe_code)]",
            "fn allow() {} // 与 unsafe_code 无关",
            "let unsafe_code_count = 1;",
        ];
        for case in clean {
            assert!(unsafe_allow_lines(case).is_empty(), "不应命中：{case:?}");
        }
    }

    #[test]
    fn arc_005_unsafe_allow_reports_one_based_line_numbers() {
        let text =
            "fn a() {}\n// 注释\n\n#![allow(unsafe_code)]\nfn b() {}\n#[allow(unsafe_code)]\n";
        assert_eq!(unsafe_allow_lines(text), [4, 6]);
    }

    #[test]
    fn arc_005_unsafe_allowlist_scan_accepts_platform_files_and_rejects_others() {
        let root = std::env::temp_dir().join(format!("clairmap-xtask-arch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |relative: &str, text: &str| {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
            std::fs::write(path, text).expect("写文件");
        };
        let allow = "#![allow(unsafe_code)]\nfn main() {}\n";
        // 白名单内的两个文件放开 unsafe 是允许的。
        write("crates/clairmap-platform/src/win.rs", allow);
        write("crates/clairmap-platform/src/unix.rs", allow);
        // 其他位置（含同一 crate 的其他文件、集成测试、其他 crate）一律不行。
        write("crates/clairmap-platform/src/location.rs", allow);
        write("crates/clairmap-platform/tests/common/mod.rs", allow);
        write(
            "crates/clairmap-core/src/lib.rs",
            "fn ok() {}\n// allow(unsafe_code) 只在注释里\n",
        );
        write(
            "crates/clairmap-cli/src/main.rs",
            "#[allow(\n    unsafe_code\n)]\nfn f() {}\n",
        );

        let mut errors = Vec::new();
        super::check_unsafe_allowlist(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 3, "{errors:#?}");
        let joined = errors.join("\n");
        assert!(
            joined.contains("crates/clairmap-platform/src/location.rs:1"),
            "{joined}"
        );
        assert!(
            joined.contains("crates/clairmap-platform/tests/common/mod.rs:1"),
            "{joined}"
        );
        assert!(
            joined.contains("crates/clairmap-cli/src/main.rs:1"),
            "{joined}"
        );
        assert!(
            errors.iter().all(
                |error| !error.starts_with("crates/clairmap-platform/src/win.rs")
                    && !error.starts_with("crates/clairmap-platform/src/unix.rs")
            ),
            "{joined}"
        );
        assert!(joined.contains("ADR-0026"));
    }

    #[test]
    fn arc_005_unsafe_allowlist_names_the_platform_files_and_the_rar_ffi() {
        assert_eq!(
            UNSAFE_ALLOWED_FILES,
            [
                "crates/clairmap-platform/src/win.rs",
                "crates/clairmap-platform/src/unix.rs",
                "crates/clairmap-platform/src/sandbox_win.rs",
                "crates/clairmap-platform/src/sandbox_unix.rs",
                "crates/clairmap-worker/src/kinds/container/rar/ffi.rs",
            ]
        );
    }

    // 静态规则归 ARC-005（ADR-0036 D65 第 4 点）：worker 里只放行 RAR 的 FFI 镜像一个文件，
    // 同目录的解析主体、安全包装、测试与 worker 的其他文件写了 `allow(unsafe_code)` 照样报错。
    #[test]
    fn arc_005_unsafe_allowlist_admits_only_the_rar_ffi_in_the_worker() {
        let root =
            std::env::temp_dir().join(format!("clairmap-xtask-arch-rar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |relative: &str, text: &str| {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
            std::fs::write(path, text).expect("写文件");
        };
        let dir = "crates/clairmap-worker/src/kinds/container";
        let allow = "#![allow(unsafe_code)]\n";
        write(&format!("{dir}/rar/ffi.rs"), allow);
        for other in [
            "rar.rs",
            "rar/shim.rs",
            "rar/tests.rs",
            "archive/ffi.rs",
            "../../main.rs",
            "../../../tests/rar.rs",
        ] {
            write(&format!("{dir}/{other}"), allow);
        }

        let mut errors = Vec::new();
        super::check_unsafe_allowlist(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 6, "{errors:#?}");
        let joined = errors.join("\n");
        assert!(joined.contains("ADR-0036"), "{joined}");
        for path in [
            "crates/clairmap-worker/src/kinds/container/rar.rs:1",
            "crates/clairmap-worker/src/kinds/container/rar/shim.rs:1",
            "crates/clairmap-worker/src/kinds/container/rar/tests.rs:1",
            "crates/clairmap-worker/src/kinds/container/archive/ffi.rs:1",
            "crates/clairmap-worker/src/main.rs:1",
            "crates/clairmap-worker/tests/rar.rs:1",
        ] {
            assert!(
                errors.iter().any(|error| error.starts_with(path)),
                "{path}：{errors:#?}"
            );
        }
        assert!(
            !joined.contains("rar/ffi.rs:"),
            "RAR 的 FFI 镜像在白名单里：{joined}"
        );
    }

    #[test]
    fn arc_005_unsafe_allowlist_admits_the_sandbox_platform_files_but_not_the_facade_or_worker() {
        let root =
            std::env::temp_dir().join(format!("clairmap-xtask-arch-sbx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |relative: &str, text: &str| {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
            std::fs::write(path, text).expect("写文件");
        };
        let allow = "#![allow(unsafe_code)]\n";
        write("crates/clairmap-platform/src/sandbox_win.rs", allow);
        write("crates/clairmap-platform/src/sandbox_unix.rs", allow);
        // 门面、纯数据的规则文件与 worker 自己都不在白名单里
        write("crates/clairmap-platform/src/sandbox.rs", allow);
        write("crates/clairmap-platform/src/seccomp_rules.rs", allow);
        write("crates/clairmap-worker/src/main.rs", allow);

        let mut errors = Vec::new();
        super::check_unsafe_allowlist(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 3, "{errors:#?}");
        for path in [
            "crates/clairmap-platform/src/sandbox.rs:1",
            "crates/clairmap-platform/src/seccomp_rules.rs:1",
            "crates/clairmap-worker/src/main.rs:1",
        ] {
            assert!(
                errors.iter().any(|error| error.starts_with(path)),
                "{path}：{errors:#?}"
            );
        }
    }

    #[test]
    fn arc_005_the_worker_may_not_depend_on_core_database_crypto_or_network_crates() {
        assert!(WORKSPACE_CRATES.contains(&("clairmap-worker", Role::Worker)));
        for forbidden in [
            "rusqlite",
            "libsqlite3-sys",
            "chacha20poly1305",
            "ed25519-dalek",
            "hkdf",
            "openssl-sys",
            "reqwest",
            "hyper",
            "tokio",
            "mio",
            "socket2",
            "ureq",
            "curl",
            "native-tls",
            "rustls",
        ] {
            assert!(WORKER_FORBIDDEN.contains(&forbidden), "{forbidden}");
            let errors = dependency_errors("clairmap-worker", &["clairmap-contracts", forbidden]);
            assert_eq!(errors.len(), 1, "{forbidden}：{errors:?}");
            assert!(
                errors[0].contains("clairmap-worker") && errors[0].contains(forbidden),
                "{errors:?}"
            );
        }
        // clairmap-core 同时被禁止依赖表与分层规则拦住；clairmap-cli 由分层规则拦住
        let errors = dependency_errors("clairmap-worker", &["clairmap-core"]);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors.iter().any(|error| error.contains("分层规则")));
        assert_eq!(
            dependency_errors("clairmap-worker", &["clairmap-cli"]).len(),
            1
        );
        // worker 正当的依赖：契约、平台、serde 与哈希
        assert!(
            dependency_errors(
                "clairmap-worker",
                &[
                    "clairmap-contracts",
                    "clairmap-platform",
                    "serde",
                    "serde_json",
                    "sha2",
                    "url"
                ]
            )
            .is_empty()
        );
        // 加密部分与适配层禁止表一致（只有 sha2 除外）
        for crypto in [
            "chacha20poly1305",
            "chacha20",
            "poly1305",
            "aead",
            "aead-stream",
            "aes-gcm",
            "ring",
            "aws-lc-rs",
            "ed25519-dalek",
            "x25519-dalek",
            "hkdf",
            "openssl",
            "openssl-sys",
        ] {
            assert!(ADAPTER_FORBIDDEN.contains(&crypto), "{crypto}");
            assert!(WORKER_FORBIDDEN.contains(&crypto), "{crypto}");
        }
        // hmac 是容器解密（ZIP AES、Office）要用的：不在整表禁止里，只在容器目录下允许（WORKER_CONTAINER_ONLY）。
        assert!(ADAPTER_FORBIDDEN.contains(&"hmac"));
        assert!(!WORKER_FORBIDDEN.contains(&"hmac"));
        assert!(WORKER_CONTAINER_ONLY.contains(&"hmac"));
        assert!(!WORKER_FORBIDDEN.contains(&"sha2"));
        // 别的角色不受这张表约束
        assert!(dependency_errors("clairmap-platform", &["socket2"]).is_empty());
        assert!(LAYERS.iter().any(|(layer, _)| *layer == "clairmap-worker"));
    }

    #[test]
    fn arc_005_the_core_may_not_depend_on_parser_crates() {
        for forbidden in [
            "zip",
            "flate2",
            "tar",
            "bzip2",
            "xz2",
            "lzma-rs",
            "sevenz-rust",
            "unrar",
            "quick-xml",
            "roxmltree",
            "xml-rs",
            "lopdf",
            "pdf",
            "pdf-extract",
            "calamine",
            "docx-rs",
            "image",
            "cfb",
            "msg_parser",
            "mailparse",
        ] {
            assert!(CORE_FORBIDDEN_PARSERS.contains(&forbidden), "{forbidden}");
            let errors = dependency_errors("clairmap-core", &["clairmap-contracts", forbidden]);
            // 同时登记在 `WORKER_ONLY_PARSERS` 里的（quick-xml）两张表都报；其余只有核心的禁止表报。
            let expected = usize::from(WORKER_ONLY_PARSERS.contains(&forbidden)) + 1;
            assert_eq!(errors.len(), expected, "{forbidden}：{errors:?}");
            assert!(
                errors[0].contains("clairmap-core") && errors[0].contains(forbidden),
                "{errors:?}"
            );
            // 只约束核心：worker 正是这些 crate 该在的地方
            assert!(dependency_errors("clairmap-worker", &[forbidden]).is_empty());
        }
        // 核心现有的正当依赖不受影响
        assert!(
            dependency_errors(
                "clairmap-core",
                &[
                    "clairmap-contracts",
                    "clairmap-platform",
                    "rusqlite",
                    "encoding_rs",
                    "globset",
                    "toml",
                    "serde_json",
                    "sha2",
                ]
            )
            .is_empty()
        );
        // 名字要整个相等
        assert!(
            dependency_errors("clairmap-core", &["zipper", "image-meta", "pdf-writer"]).is_empty()
        );
        // 核心现有的正当依赖里的 `toml`（配置文件）不在 worker 专用表里
        assert!(dependency_errors("clairmap-core", &["toml"]).is_empty());
    }

    // REQ: ARC-010（解析器依赖只在 worker；ADR-0035 D57 第 2 点）
    #[test]
    fn arc_010_parser_crates_may_only_be_dependencies_of_the_worker() {
        assert!(WORKSPACE_CRATES.contains(&("clairmap-worker", Role::Worker)));
        for parser in ["csv", "quick-xml", "saphyr-parser", "toml_edit"] {
            assert!(WORKER_ONLY_PARSERS.contains(&parser), "{parser}");
            // worker 可以依赖；其余每个角色都不行
            assert!(
                dependency_errors("clairmap-worker", &[parser]).is_empty(),
                "{parser}"
            );
            for (name, _) in WORKSPACE_CRATES {
                if *name == "clairmap-worker" {
                    continue;
                }
                let errors = dependency_errors(name, &["clairmap-contracts", parser]);
                assert!(
                    errors.iter().any(|error| error.contains(name)
                        && error.contains(parser)
                        && error.contains("只能出现在 clairmap-worker")),
                    "{name} 依赖 {parser} 应被拒绝：{errors:?}"
                );
            }
            // 未登记的 crate 同样被拒（默认拒绝）
            assert!(
                dependency_errors("clairmap-mcp", &[parser])
                    .iter()
                    .any(|error| error.contains("只能出现在 clairmap-worker")),
                "{parser}"
            );
        }
        // 核心同时被两张表拦住的 crate（quick-xml）：两条都报，说明各自清楚
        let errors = dependency_errors("clairmap-core", &["quick-xml"]);
        assert_eq!(errors.len(), 2, "{errors:?}");
    }

    // REQ: ARC-010（登记表自洽）
    #[test]
    fn arc_010_the_worker_only_parser_registry_is_well_formed() {
        let mut seen = std::collections::BTreeSet::new();
        for parser in WORKER_ONLY_PARSERS {
            assert!(seen.insert(*parser), "登记表重复：{parser}");
            assert!(
                parser.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b == b'-'
                    || b == b'_'),
                "crate 名：{parser}"
            );
            // 表里的每一项都不得在 worker 的禁止表里（否则 worker 自己也用不了）
            assert!(
                !WORKER_FORBIDDEN.contains(parser),
                "{parser} 不能同时在 WORKER_FORBIDDEN 里"
            );
        }
        // 本切片登记的四个解析器库都在表里（ADR-0035 D57 第 1 点：csv、quick-xml、YAML 解析器、toml）
        for parser in ["csv", "quick-xml", "toml_edit"] {
            assert!(WORKER_ONLY_PARSERS.contains(&parser), "{parser}");
        }
        // 配置文件用的 `toml` 是程序自己的配置（契约、核心、xtask 都用），不是解析不可信内容的 crate，不登记
        assert!(!WORKER_ONLY_PARSERS.contains(&"toml"));
        assert!(
            WORKER_ONLY_PARSERS
                .iter()
                .any(|parser| *parser == "saphyr-parser"
                    || *parser == "serde_yaml"
                    || *parser == "yaml-rust2"),
            "YAML 解析器至少登记一个"
        );
        // 切片 5 的容器解析候选都在表里（未选定具体版本，先登记；加进 worker 依赖时不再改这张表）
        for parser in [
            "zip",
            "sevenz-rust2",
            "tar",
            "flate2",
            "bzip2",
            "calamine",
            "cfb",
            "plist",
            "goblin",
            "evtx",
            // 轨道 A1 实际接入的解压与解码库（纯 Rust）
            "lzma-rust2",
            "ppmd-rust",
        ] {
            assert!(WORKER_ONLY_PARSERS.contains(&parser), "{parser}");
        }
    }

    // REQ: ARC-010（解密与 KDF crate 只在容器解析器目录下使用；ADR-0036 D65、D66）
    #[test]
    fn arc_010_container_only_crypto_crates_stay_under_the_container_parser() {
        let mut seen = std::collections::BTreeSet::new();
        for krate in WORKER_CONTAINER_ONLY {
            assert!(seen.insert(*krate), "登记重复：{krate}");
            assert!(
                krate
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "crate 名：{krate}"
            );
            // 这些 crate 不再整表禁止（否则容器解析器自己也用不了）
            assert!(
                !WORKER_FORBIDDEN.contains(krate),
                "{krate} 不能同时在 WORKER_FORBIDDEN 里"
            );
        }
        let root =
            std::env::temp_dir().join(format!("clairmap-xtask-container-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |relative: &str, text: &str| {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
            std::fs::write(path, text).expect("写文件");
        };
        // 容器目录下：允许（含测试代码）
        write(
            "crates/clairmap-worker/src/kinds/container/crypto.rs",
            "use aes::Aes256;\nuse hmac::Hmac;\n",
        );
        // 别的文件：报错（行号从 1 起）
        write(
            "crates/clairmap-worker/src/kinds/text/plain.rs",
            "use sha1::Sha1;\nconst S: &str = \"use aes;\";\n",
        );
        write(
            "crates/clairmap-worker/src/session.rs",
            "pub(crate) fn f() {}\n    use ctr::Ctr128BE;\n",
        );
        // 注释里的示例不算
        write(
            "crates/clairmap-worker/src/frame.rs",
            "// use pbkdf2::pbkdf2;\n//! 禁止 use hmac::Hmac\n",
        );
        let mut errors = Vec::new();
        check_container_crypto_placement(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(errors.len(), 2, "{errors:#?}");
        assert!(
            errors[0].starts_with("crates/clairmap-worker/src/kinds/text/plain.rs:1 [ARC-010]"),
            "{errors:#?}"
        );
        assert!(
            errors[1].starts_with("crates/clairmap-worker/src/session.rs:2 [ARC-010]"),
            "{errors:#?}"
        );
        assert!(
            errors
                .iter()
                .all(|error| error.contains(CONTAINER_PARSER_DIR)),
            "{errors:#?}"
        );
    }

    /// 依赖列表：（依赖名，种类）。种类为 `None` 表示普通依赖。
    type Dependencies = &'static [(&'static str, Option<&'static str>)];

    /// 一份 `cargo metadata --no-deps` 的输出：（包名，依赖列表）。
    fn metadata(packages: &[(&str, Dependencies)]) -> Value {
        json!({
            "packages": packages.iter().map(|(name, dependencies)| json!({
                "name": name,
                "dependencies": dependencies.iter().map(|(dependency, kind)| json!({
                    "name": dependency,
                    "kind": kind,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }

    /// 工作区里登记过的全部 crate，各带一份无害的依赖。
    fn registered_packages() -> Vec<(&'static str, Dependencies)> {
        WORKSPACE_CRATES
            .iter()
            .map(|(name, _)| (*name, &[][..]))
            .collect()
    }

    fn metadata_errors(metadata: &Value) -> Vec<String> {
        let mut errors = Vec::new();
        check_metadata(metadata, &mut errors).expect("解析");
        errors
    }

    /// 规则引擎的依赖白名单（ADR-0039 D91 第 1 点）：名单里的 13 个依赖都允许，名单外的任何依赖都报错。
    #[test]
    fn arc_005_the_rules_crate_may_only_depend_on_the_allowlist() {
        assert!(WORKSPACE_CRATES.contains(&("clairmap-rules", Role::Rules)));
        assert_eq!(
            RULES_ALLOWED,
            [
                "clairmap-contracts",
                "regex",
                "regex-automata",
                "regex-syntax",
                "aho-corasick",
                "sha2",
                "sha3",
                "base64",
                "serde",
                "serde_json",
                "toml",
                "idna",
                "idna_adapter",
            ]
        );
        assert!(
            dependency_errors("clairmap-rules", RULES_ALLOWED).is_empty(),
            "名单里的依赖都允许"
        );
        for forbidden in [
            "clairmap-core",
            "clairmap-cli",
            "clairmap-platform",
            "clairmap-worker",
            "rusqlite",
            "tokio",
            "std",
            "url",
            "encoding_rs",
            "ed25519-dalek",
        ] {
            let errors = dependency_errors("clairmap-rules", &["clairmap-contracts", forbidden]);
            assert!(
                errors.iter().any(|error| error.contains("clairmap-rules")
                    && error.contains(forbidden)
                    && error.contains("ADR-0039")),
                "{forbidden}：{errors:?}"
            );
        }
        // 核心与 xtask 可以依赖它；适配层与沙箱 worker 不可以。
        assert!(dependency_errors("clairmap-core", &["clairmap-rules"]).is_empty());
        assert!(dependency_errors("xtask", &["clairmap-rules"]).is_empty());
        for (name, dependencies) in [
            ("clairmap-cli", &["clairmap-core", "clairmap-rules"][..]),
            (
                "clairmap-worker",
                &["clairmap-contracts", "clairmap-rules"][..],
            ),
        ] {
            let errors = dependency_errors(name, dependencies);
            assert!(
                errors
                    .iter()
                    .any(|error| error.contains(name) && error.contains("clairmap-rules")),
                "{name}：{errors:?}"
            );
        }
    }

    /// 规则引擎的源码里不得出现 `std::fs`、`std::process`、`std::net` 与 `unsafe`（`forbid(unsafe_code)` 除外）；
    /// 注释与字符串里的写法不算。
    #[test]
    fn arc_005_rules_sources_touch_no_filesystem_process_network_or_unsafe() {
        let root =
            std::env::temp_dir().join(format!("clairmap-xtask-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |relative: &str, text: &str| {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
            std::fs::write(path, text).expect("写文件");
        };
        let src = "crates/clairmap-rules/src";
        write(
            &format!("{src}/lib.rs"),
            "#![forbid(unsafe_code)]\n//! 文档里提到 std::fs 与 unsafe { }\nuse std::time::Instant;\n\
             pub const S: &str = \"std::process::Command\";\n",
        );
        write(
            &format!("{src}/engine/mod.rs"),
            "use std::collections::BTreeSet;\npub fn f() -> Instant { Instant::now() }\n",
        );
        let mut errors = Vec::new();
        check_rules_sources(&root, &mut errors).expect("扫描");
        assert!(errors.is_empty(), "干净的源码不报：{errors:#?}");

        write(
            &format!("{src}/pack.rs"),
            "pub fn a() { let _ = std::fs::read(\"x\"); }\n\
             pub fn b() { let _ = std::process::Command::new(\"x\"); }\n\
             pub fn c() -> std::net::TcpStream { todo!() }\n\
             use std::{io, net};\n\
             pub fn d() { unsafe { } }\n\
             pub unsafe fn e() {}\n",
        );
        let mut errors = Vec::new();
        check_rules_sources(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        let joined = errors.join("\n");
        for (path, line, what) in [
            ("crates/clairmap-rules/src/pack.rs", 1, "std::fs"),
            ("crates/clairmap-rules/src/pack.rs", 2, "std::process"),
            ("crates/clairmap-rules/src/pack.rs", 3, "std::net"),
            (
                "crates/clairmap-rules/src/pack.rs",
                4,
                "use std::{…fs|process|net…}",
            ),
            ("crates/clairmap-rules/src/pack.rs", 5, "unsafe"),
            ("crates/clairmap-rules/src/pack.rs", 6, "unsafe"),
        ] {
            assert!(
                errors
                    .iter()
                    .any(|error| error.starts_with(&format!("{path}:{line} "))
                        && error.contains(what)),
                "{path}:{line} 应报 {what}：{joined}"
            );
        }
        assert_eq!(errors.len(), 6, "{joined}");
        // 目录不存在时什么也不做（最小工作区）。
        let mut errors = Vec::new();
        check_rules_sources(
            &std::env::temp_dir().join("clairmap-xtask-no-rules"),
            &mut errors,
        )
        .expect("扫描");
        assert!(errors.is_empty());
    }

    #[test]
    fn plt_001_every_registered_crate_has_a_role_and_the_registry_has_no_duplicates() {
        let mut names: Vec<&str> = WORKSPACE_CRATES.iter().map(|(name, _)| *name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(
            names.len(),
            WORKSPACE_CRATES.len(),
            "登记表里有重复的 crate"
        );
        // 哨兵：没有适配层与核心就等于整个依赖检查形同虚设
        assert!(WORKSPACE_CRATES.contains(&("clairmap-cli", Role::Adapter)));
        assert!(WORKSPACE_CRATES.contains(&("clairmap-core", Role::Core)));
    }

    #[test]
    fn plt_001_a_workspace_crate_that_is_not_registered_is_an_error() {
        let mut packages = registered_packages();
        packages.push(("clairmap-mcp", &[("rusqlite", None)][..]));
        let errors = metadata_errors(&metadata(&packages));
        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert!(
            errors[0].contains("clairmap-mcp") && errors[0].contains("WORKSPACE_CRATES"),
            "{errors:#?}"
        );
        // 登记文案连成一句话，不夹着缩进空白
        assert!(!errors[0].contains("  "), "{}", errors[0]);
    }

    #[test]
    fn plt_001_a_registered_adapter_may_not_reach_the_database_or_crypto_through_metadata() {
        let registry: Vec<(&str, Role)> = WORKSPACE_CRATES
            .iter()
            .copied()
            .chain([("clairmap-mcp", Role::Adapter)])
            .collect();
        let mut packages = registered_packages();
        packages.push((
            "clairmap-mcp",
            &[
                ("clairmap-core", None),
                ("rusqlite", None),
                ("sha2", Some("build")),
                ("uuid", None),
                ("tempfile", Some("dev")),
            ][..],
        ));
        let mut errors = Vec::new();
        check_metadata_with(&metadata(&packages), &registry, &mut errors).expect("解析");
        assert_eq!(errors.len(), 3, "{errors:#?}");
        for forbidden in ["rusqlite", "sha2", "uuid"] {
            assert!(
                errors
                    .iter()
                    .any(|error| error.contains("clairmap-mcp") && error.contains(forbidden)),
                "{forbidden}：{errors:#?}"
            );
        }
        // 开发依赖不算：测试可以用 tempfile 之类
        assert!(!errors.iter().any(|error| error.contains("tempfile")));
    }

    /// 核心 crate 的 test-support 特性（`Engine::without_clairmap_env`、`CommandSpec::sample`）只能在开发依赖里启用：
    /// 普通依赖与构建依赖里启用、核心自己的 default 或别的特性转开它、别的 crate 的特性转开它，都会让它进入发布构建。
    #[test]
    fn plt_001_the_core_test_support_feature_is_enabled_only_from_dev_dependencies() {
        let package = |name: &str, dependencies: Value, features: Value| json!({ "name": name, "dependencies": dependencies, "features": features });
        let core_dependency = |kind: Option<&str>, features: &[&str]| json!({ "name": "clairmap-core", "kind": kind, "features": features });
        let errors_of = |packages: Vec<Value>| {
            let mut all: Vec<Value> = WORKSPACE_CRATES
                .iter()
                .filter(|(name, _)| !packages.iter().any(|package| package["name"] == *name))
                .map(|(name, _)| json!({ "name": name, "dependencies": [] }))
                .collect();
            all.extend(packages);
            metadata_errors(&json!({ "packages": all }))
        };

        // 允许：开发依赖里启用；普通依赖不带它；核心自己声明这个特性。
        let allowed = errors_of(vec![
            package(
                "clairmap-cli",
                json!([
                    core_dependency(None, &[]),
                    core_dependency(Some("dev"), &["test-support"])
                ]),
                json!({}),
            ),
            package(
                "clairmap-core",
                json!([]),
                json!({ "test-support": [], "default": [] }),
            ),
        ]);
        assert!(allowed.is_empty(), "{allowed:#?}");

        for kind in [None, Some("build")] {
            let errors = errors_of(vec![package(
                "clairmap-cli",
                json!([core_dependency(kind, &["test-support"])]),
                json!({}),
            )]);
            assert_eq!(errors.len(), 1, "{kind:?}：{errors:#?}");
            assert!(
                errors[0].contains("clairmap-cli") && errors[0].contains("dev-dependencies"),
                "{errors:#?}"
            );
        }
        for feature in ["default", "extra"] {
            let mut features = serde_json::Map::new();
            features.insert("test-support".to_string(), json!([]));
            features.insert(feature.to_string(), json!(["test-support"]));
            let errors = errors_of(vec![package(
                "clairmap-core",
                json!([]),
                Value::Object(features),
            )]);
            assert_eq!(errors.len(), 1, "{feature}：{errors:#?}");
            assert!(errors[0].contains(feature), "{errors:#?}");
        }
        for item in ["clairmap-core/test-support", "clairmap-core?/test-support"] {
            let errors = errors_of(vec![package(
                "clairmap-cli",
                json!([core_dependency(None, &[])]),
                json!({ "testing": [item] }),
            )]);
            assert_eq!(errors.len(), 1, "{item}：{errors:#?}");
            assert!(
                errors[0].contains("clairmap-cli") && errors[0].contains("testing"),
                "{errors:#?}"
            );
        }
    }

    /// 平台 crate 的 test-support 特性（固定文件系统判定的测试挂钩）同样只能在开发依赖里启用；唯一的例外是核心 crate
    /// 自己的 test-support 转开它（那个特性本身也只在开发依赖里启用）。核心的其他特性、别的 crate 转开它，或在普通依赖里启用，都报错。
    #[test]
    fn plt_001_the_platform_test_support_feature_is_enabled_only_from_dev_dependencies_or_the_core_one()
     {
        let package = |name: &str, dependencies: Value, features: Value| json!({ "name": name, "dependencies": dependencies, "features": features });
        let platform_dependency = |kind: Option<&str>, features: &[&str]| json!({ "name": "clairmap-platform", "kind": kind, "features": features });
        let errors_of = |packages: Vec<Value>| {
            let mut all: Vec<Value> = WORKSPACE_CRATES
                .iter()
                .filter(|(name, _)| !packages.iter().any(|package| package["name"] == *name))
                .map(|(name, _)| json!({ "name": name, "dependencies": [] }))
                .collect();
            all.extend(packages);
            metadata_errors(&json!({ "packages": all }))
        };

        // 允许：核心在开发依赖里启用、核心自己的 test-support 转开它；平台自己声明这个特性。
        let allowed = errors_of(vec![
            package(
                "clairmap-core",
                json!([
                    platform_dependency(None, &[]),
                    platform_dependency(Some("dev"), &["test-support"])
                ]),
                json!({ "test-support": ["clairmap-platform/test-support"], "default": [] }),
            ),
            package(
                "clairmap-platform",
                json!([]),
                json!({ "test-support": [], "crash-probe": [], "default": [] }),
            ),
        ]);
        assert!(allowed.is_empty(), "{allowed:#?}");

        for kind in [None, Some("build")] {
            let errors = errors_of(vec![package(
                "clairmap-core",
                json!([platform_dependency(kind, &["test-support"])]),
                json!({}),
            )]);
            assert_eq!(errors.len(), 1, "{kind:?}：{errors:#?}");
            assert!(
                errors[0].contains("clairmap-platform") && errors[0].contains("dev-dependencies"),
                "{errors:#?}"
            );
        }
        // 核心的别的特性、别的 crate 的特性转开它：报错。
        for (name, feature) in [
            ("clairmap-core", "default"),
            ("clairmap-core", "extra"),
            ("clairmap-cli", "testing"),
        ] {
            let mut features = serde_json::Map::new();
            features.insert(
                feature.to_string(),
                json!(["clairmap-platform/test-support"]),
            );
            let errors = errors_of(vec![package(name, json!([]), Value::Object(features))]);
            assert_eq!(errors.len(), 1, "{name} {feature}：{errors:#?}");
            assert!(
                errors[0].contains(name) && errors[0].contains(feature),
                "{errors:#?}"
            );
        }
        // 平台自己的 default 或别的特性转开它：报错。
        let errors = errors_of(vec![package(
            "clairmap-platform",
            json!([]),
            json!({ "test-support": [], "default": ["test-support"] }),
        )]);
        assert_eq!(errors.len(), 1, "{errors:#?}");
    }

    #[test]
    fn plt_001_a_registered_crate_that_disappears_from_the_workspace_is_an_error() {
        let packages: Vec<_> = registered_packages()
            .into_iter()
            .filter(|(name, _)| *name != "clairmap-core")
            .collect();
        let errors = metadata_errors(&metadata(&packages));
        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert!(
            errors[0].contains("clairmap-core") && errors[0].contains("CORE_SRC"),
            "{errors:#?}"
        );
    }

    #[test]
    fn plt_001_metadata_without_packages_or_names_is_an_error_not_a_pass() {
        let mut errors = Vec::new();
        assert!(check_metadata(&json!({}), &mut errors).is_err());
        assert!(
            check_metadata(
                &json!({ "packages": [{ "dependencies": [] }] }),
                &mut errors
            )
            .is_err()
        );
    }

    #[test]
    fn plt_001_the_real_workspace_is_fully_classified_and_clean() {
        // 接线测试：真的跑一遍 `cargo metadata`（--no-deps，不联网），解析、过滤开发依赖、套用规则
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 位于工作区根目录下");
        let mut errors = Vec::new();
        check_dependencies(root, &mut errors).expect("cargo metadata");
        assert!(errors.is_empty(), "{errors:#?}");
    }
}
