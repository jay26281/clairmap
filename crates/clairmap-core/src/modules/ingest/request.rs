//! 导入请求的校验、规范化与根的解析（设计 6.1；ING-001、002、005、006、007、011）。
//!
//! 命令层把参数与有效配置交给 [`prepare`]：先 [`ImportSpec::parse`]（只看文本：大小、glob、来源、`--source-for`、扩展名、
//! 数值上界；唯一接触系统的是取当前目录来把根路径绝对化），再 [`ImportSpec::resolve`]（经 `clairmap_platform::source`
//! 解析根、去重、识别嵌套、做自身数据保护）。结果 [`ImportPlan`] 交给遍历（`walk.rs`）与单文件读取（`file.rs`）。
//!
//! # 规则要点
//!
//! - **根文本先校验再绝对化**：`std::path::absolute` 会改写 Windows 的保留名与末尾的点（`CON` 变 `\\.\CON`，`file.` 变 `file`），
//!   所以先经 `source::validate_root_text` 拒绝，违规一律 `USAGE`；
//! - **根可以是链接**：`source::resolve_root` 解析一次，之后遍历在规范路径上进行；出处里的 `abs_path` 保留用户给的绝对形式；
//! - **根不可用**（不存在、无权读取）记为 `failed` 条目；**所有根都不可用**时返回 `NotFound`，不建批次；
//! - **去重与嵌套**：标识相同的根只保留第一个；某个根落在另一个目录根之内时，外层遍历跳过它（由内层根自己导入），
//!   所以同一路径在一个批次里只有一个条目；
//! - **自身数据保护**：根落在数据目录或密钥目录之内、或其标识等于这些目录或密钥文件的标识（含硬链接形式的副本），返回
//!   `Denied(own_data)`（由调用方在全局链记 `denied`）；根是它们的祖先时继续，遍历时跳过（原因码 `own_data`）；
//! - **`--source-for <路径>=<来源>`**：对值里每个 `=` 的位置，左半绝对化后与某个给定根相同才算；取最长的匹配；没有匹配 `USAGE`；
//! - **大小文本**：K/M/G/T 与 KB/MB/GB/TB（含 B、KiB 等写法）一律按 1024 进制；
//! - **glob**：不含 `/` 的模式匹配任意深度的文件名（目录也按名称匹配），含 `/` 的匹配相对根的路径，`**` 跨目录；
//!   Windows 与 macOS 不区分大小写，Linux 区分。
//!
//! 错误信息只含写死的说明，不回显输入（红线 1）。`depth` 隐含递归（给了深度就是要进入子目录）。
//! `request_key` 只由 [`ImportPlan::request_key`] 用项目 ID 密钥计算：规范化请求不含 `io_threads`、`max_items`、`fresh`。

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};

use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::{DuplicatePolicy, ImportParams, ReadAs, codes};
use clairmap_platform::location;
use clairmap_platform::source::{self, EntryKind, FileId, ResolvedRoot};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Serialize;

use super::error::IngestError;
use super::file::io_reason;
use super::{
    DEFAULT_IO_THREADS_MAX, DEFAULT_MAX_ITEMS, IO_THREADS_RANGE, ImportRequest, MAX_DEPTH,
    MAX_DIR_ENTRIES, MAX_ITEMS_CAP, MAX_PATH_STORED, SKIPPED_ITEMS_CAP,
};
use crate::infra::ids::HmacIds;

/// 本平台的文件系统默认是否不区分大小写（Windows、macOS）。
pub(crate) const CASE_INSENSITIVE_FS: bool = cfg!(any(windows, target_os = "macos"));

/// 来源说明的最大字符数（同项目名称）。
pub(crate) const SOURCE_MAX_CHARS: usize = 200;

/// 命令参数 `max_files`（命令行的 `--max-files`）给了 0。
const MAX_FILES_CLI_ZERO: &str = "max_files（命令参数）至少为 1";

/// 配置里 `import.max_files` 是 0（`config set` 接受 0，导入时才拒绝）。报错以“键（配置）”开头：命令层
/// （`commands/ingest.rs` 的 `config_key_of`）据此把建议换成 `clairmap config get` 与 `clairmap config unset` 这个键；
/// 改这几句的写法要同步它，命令层的测试守着这一点。
const MAX_FILES_CONFIG_ZERO: &str = "import.max_files（配置）至少为 1";

/// 配置里 `import.max_file_size_mb` 乘 1 MiB 会溢出 64 位整数。
const MAX_FILE_SIZE_MB_CONFIG_TOO_LARGE: &str = "import.max_file_size_mb（配置）太大";

/// 规范化请求 JSON 的版本：规则变化而希望旧请求不再被识别为“同一个请求”时升版本。
const CANONICAL_VERSION: u32 = 1;

// ---------------------------------------------------------------------------------------------
// 资源上界
// ---------------------------------------------------------------------------------------------

/// 遍历的资源上界。缺省取 `mod.rs` 里的常量与配置；测试里把字段调低，验证各上界的行为（设计 6.1 末条）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// 目录深度上限（导入根为 0 层），超出的子目录记 `skipped(too_deep)`。
    pub(crate) max_depth: usize,
    /// 单个目录最多处理的条目数，超出的目录记 `skipped(dir_too_large)`。
    pub(crate) max_dir_entries: usize,
    /// 一个批次最多枚举的文件数（`import.max_files`），超出就停止枚举，报告 `limits_hit = too_many_files`。
    pub(crate) max_files: u64,
    /// 存进库里的路径的最大长度（Windows 为 UTF-16 单元，Unix 为字节），超出的记 `skipped(path_too_long)`。
    pub(crate) max_path_units: usize,
    /// 被跳过的条目最多持久化的条数（文件与目录各自计），超出的只计数。
    pub(crate) skipped_items_cap: u64,
}

impl Limits {
    /// 常量给出的缺省上界，文件数上限由配置与命令行决定。
    pub(crate) const fn new(max_files: u64) -> Self {
        Self {
            max_depth: MAX_DEPTH,
            max_dir_entries: MAX_DIR_ENTRIES,
            max_files,
            max_path_units: MAX_PATH_STORED,
            skipped_items_cap: SKIPPED_ITEMS_CAP,
        }
    }
}

/// 并行读取线程数：配置值钳制在 1..=32；未设置时取 `min(4, CPU 核数)`，同样落在范围内。
pub(crate) fn effective_io_threads(configured: Option<u32>, available: usize) -> usize {
    let wanted = match configured {
        Some(count) => usize::try_from(count).unwrap_or(usize::MAX),
        None => available.min(DEFAULT_IO_THREADS_MAX),
    };
    wanted.clamp(*IO_THREADS_RANGE.start(), *IO_THREADS_RANGE.end())
}

// ---------------------------------------------------------------------------------------------
// 文本规则：大小、来源、扩展名、glob
// ---------------------------------------------------------------------------------------------

fn usage(reason: &'static str) -> IngestError {
    IngestError::Usage { reason }
}

/// 大小文本（`500M`、`2G`、`1024`）转字节数：整数加可选单位 B、K/KB/KiB、M/MB/MiB、G/GB/GiB、T/TB/TiB（不区分大小写），
/// 一律按 1024 进制。小数、负数、空文本、未知单位与溢出都是 `USAGE`。
pub(crate) fn parse_size(text: &str) -> Result<u64, IngestError> {
    const BAD: &str =
        "大小无效：写法如 500M、2G（单位 K、M、G、T 或 KB、MB、GB、TB，均按 1024 进制）";
    let text = text.trim();
    let digits_end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, unit) = text.split_at(digits_end);
    if digits.is_empty() {
        return Err(usage(BAD));
    }
    let value: u64 = digits.parse().map_err(|_| usage(BAD))?;
    let shift = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 0,
        "k" | "kb" | "kib" => 10,
        "m" | "mb" | "mib" => 20,
        "g" | "gb" | "gib" => 30,
        "t" | "tb" | "tib" => 40,
        _ => return Err(usage(BAD)),
    };
    value.checked_mul(1u64 << shift).ok_or_else(|| usage(BAD))
}

/// 不允许出现在来源说明里的字符：控制字符，以及终端显示要转义的全部不可见字符（`text::is_unsafe_char`：行与段分隔符、
/// 阿拉伯字母标记、零宽、双向控制、BOM 等）。集合只有 `text` 里的一份，项目名称的校验用同一份（CLI-10）。
fn is_forbidden_char(c: char) -> bool {
    c.is_control() || crate::text::is_unsafe_char(c)
}

/// 来源说明（ING-006）：去首尾空白、至多 200 个字符、不含控制字符与不可见的格式字符；空文本返回 `None`（存 NULL）。
pub(crate) fn normalize_source(text: &str) -> Result<Option<String>, IngestError> {
    let value = text.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().any(is_forbidden_char) {
        return Err(usage("来源说明含有控制字符或不可见的格式字符"));
    }
    if value.chars().count() > SOURCE_MAX_CHARS {
        return Err(usage("来源说明太长（最多 200 个字符）"));
    }
    Ok(Some(value.to_string()))
}

/// 扩展名名单里的一项：去首尾空白与开头的一个点，小写。含点、分隔符、控制字符或为空的项是 `USAGE`。
fn normalize_extension(text: &str) -> Result<String, IngestError> {
    let value = text.trim();
    let value = value.strip_prefix('.').unwrap_or(value);
    if value.is_empty()
        || value
            .chars()
            .any(|c| c == '.' || c == '/' || c == '\\' || c.is_control() || c.is_whitespace())
    {
        return Err(usage("扩展名名单含无效项（写法如 docx，不含点与空白）"));
    }
    Ok(value.to_lowercase())
}

/// 文件名的扩展名（小写）。`.env` 这类只有前导点的名字没有扩展名，空扩展名也算没有。
pub(crate) fn extension_of(name: &OsStr) -> Option<String> {
    let extension = Path::new(name).extension()?.to_string_lossy();
    (!extension.is_empty()).then(|| extension.to_lowercase())
}

/// 一组 glob：名称模式（不含 `/`，匹配任意深度的名称）与路径模式（含 `/`，匹配相对导入根的路径）。
pub(crate) struct PatternSet {
    names: GlobSet,
    paths: GlobSet,
    empty: bool,
}

impl PatternSet {
    /// 编译一组模式。`case_insensitive` 为真时不区分大小写（Windows 与 macOS 的默认）。
    ///
    /// 写法规则：Windows 上 `\` 当作 `/`；去掉结尾的 `/`（`docs/` 即名为 `docs` 的条目）；含 `/` 的是路径模式，
    /// 去掉开头的 `/`（`/docs/*.md` 与 `docs/*.md` 相同，都锚定在导入根）；`*` 不跨 `/`，`**` 跨目录。
    pub(crate) fn compile(
        patterns: &[String],
        case_insensitive: bool,
    ) -> Result<Self, IngestError> {
        let mut names = GlobSetBuilder::new();
        let mut paths = GlobSetBuilder::new();
        for pattern in patterns {
            let mut text = if cfg!(windows) {
                pattern.replace('\\', "/")
            } else {
                pattern.clone()
            };
            while text.ends_with('/') {
                text.pop();
            }
            if text.is_empty() || text.chars().any(|c| c == '\0') {
                return Err(usage("glob 模式无效：不能为空"));
            }
            let is_path = text.contains('/');
            let text = text.trim_start_matches('/');
            if text.is_empty() {
                return Err(usage("glob 模式无效：不能为空"));
            }
            let glob = GlobBuilder::new(text)
                .case_insensitive(case_insensitive)
                .literal_separator(true)
                .build()
                .map_err(|_| usage("glob 模式无效"))?;
            if is_path {
                paths.add(glob);
            } else {
                names.add(glob);
            }
        }
        Ok(Self {
            names: names.build().map_err(|_| usage("glob 模式无效"))?,
            paths: paths.build().map_err(|_| usage("glob 模式无效"))?,
            empty: patterns.is_empty(),
        })
    }

    /// 没有任何模式。
    pub(crate) fn is_empty(&self) -> bool {
        self.empty
    }

    /// 条目是否匹配：`name` 是条目名，`rel` 是相对导入根的路径（`/` 分隔）。
    pub(crate) fn is_match(&self, name: &str, rel: &str) -> bool {
        self.names.is_match(name) || self.paths.is_match(rel)
    }
}

/// 过滤与遍历选项（已校验）。
pub(crate) struct Filter {
    /// 递归进入子目录。
    pub(crate) recursive: bool,
    /// 递归的最大深度（导入根为 0 层）；`None` 不限（实现上限见 [`Limits`]）。
    pub(crate) depth: Option<u32>,
    /// 跳过隐藏文件与目录。
    pub(crate) skip_hidden: bool,
    /// 允许跨文件系统（Unix）。
    pub(crate) cross_mounts: bool,
    /// 单文件大小上限（字节）；`None` 不设上限（D34）。
    pub(crate) max_size: Option<u64>,
    exclude: PatternSet,
    include: PatternSet,
    allow_extensions: Vec<String>,
    deny_extensions: Vec<String>,
}

impl Filter {
    /// 条目（文件或目录）是否被 exclude 排除。
    pub(crate) fn excluded(&self, name: &str, rel: &str) -> bool {
        !self.exclude.is_empty() && self.exclude.is_match(name, rel)
    }

    /// 给了 include 而文件不匹配。
    pub(crate) fn not_included(&self, name: &str, rel: &str) -> bool {
        !self.include.is_empty() && !self.include.is_match(name, rel)
    }

    /// 扩展名名单的裁决：在 deny 名单里 `extension_denied`；有 allow 名单而不在其中 `extension_not_allowed`；否则 `None`。
    /// 先看 deny。只是按名称筛选的便利，改个扩展名就能绕过，不是安全控制。
    pub(crate) fn extension_verdict(&self, name: &OsStr) -> Option<&'static str> {
        if self.deny_extensions.is_empty() && self.allow_extensions.is_empty() {
            return None;
        }
        let extension = extension_of(name);
        let listed = |list: &[String]| {
            extension
                .as_deref()
                .is_some_and(|ext| list.iter().any(|item| item == ext))
        };
        if listed(&self.deny_extensions) {
            return Some(codes::reason::EXTENSION_DENIED);
        }
        if !self.allow_extensions.is_empty() && !listed(&self.allow_extensions) {
            return Some(codes::reason::EXTENSION_NOT_ALLOWED);
        }
        None
    }

    /// 导入深度上限：命令行的 `--depth` 与实现上限里较小的一个。
    pub(crate) fn depth_limit(&self, limits: &Limits) -> usize {
        match self.depth {
            Some(depth) => usize::try_from(depth)
                .unwrap_or(usize::MAX)
                .min(limits.max_depth),
            None => limits.max_depth,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 路径的比较键
// ---------------------------------------------------------------------------------------------

/// 词法上去掉 `.` 与 `..` 段（Unix 的 `absolute` 不处理它们）。
fn remove_dot_segments(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => out.push(component.as_os_str()),
            },
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 路径的比较键：去掉 Windows 的 `\\?\` 前缀，Windows 上把 `/` 当作 `\`，去掉结尾的分隔符；
/// `case_insensitive` 时转小写。两个键相等就是同一个路径，键是另一个键加分隔符的前缀就是在它之内。
pub(crate) fn path_key_with(path: &Path, case_insensitive: bool) -> Vec<u8> {
    let stripped = source::strip_verbatim_prefix(path.as_os_str().as_encoded_bytes());
    let mut key = if case_insensitive {
        String::from_utf8_lossy(&stripped)
            .to_lowercase()
            .into_bytes()
    } else {
        stripped.into_owned()
    };
    if cfg!(windows) {
        for byte in &mut key {
            if *byte == b'/' {
                *byte = b'\\';
            }
        }
    }
    let separator = if cfg!(windows) { b'\\' } else { b'/' };
    while key.last() == Some(&separator) {
        key.pop();
    }
    key
}

/// 本平台默认大小写规则下的路径键。
pub(crate) fn path_key(path: &Path) -> Vec<u8> {
    path_key_with(path, CASE_INSENSITIVE_FS)
}

/// 路径键 `path` 是否等于 `dir` 或在它之内（按分隔符分界，`C:\ab` 不在 `C:\a` 之内）。
pub(crate) fn key_is_inside(path: &[u8], dir: &[u8]) -> bool {
    let separator = if cfg!(windows) { b'\\' } else { b'/' };
    path == dir || (path.starts_with(dir) && path.get(dir.len()) == Some(&separator))
}

/// 路径文本绝对化并去掉 `.` 与 `..` 后的比较键；绝对化失败（空路径等）返回 `None`。
fn lexical_root_key(text: &str, case_insensitive: bool) -> Option<Vec<u8>> {
    let absolute = std::path::absolute(Path::new(text)).ok()?;
    Some(path_key_with(
        &remove_dot_segments(&absolute),
        case_insensitive,
    ))
}

// ---------------------------------------------------------------------------------------------
// 自身数据保护
// ---------------------------------------------------------------------------------------------

/// 密钥目录里的主密钥文件名（与 `paths::MASTER_KEY_FILE` 一致，测试核对）。
pub(crate) const MASTER_KEY_FILE: &str = "master.key";
/// 数据目录里的客户端记录文件名（与 keystore 的常量一致，测试核对）。
pub(crate) const CLIENT_RECORD_FILE: &str = "client.json";
/// 数据目录里的全局库及其 WAL 与共享内存文件。
pub(crate) const GLOBAL_DB_FILES: [&str; 3] = ["global.db", "global.db-wal", "global.db-shm"];
/// 数据目录里存放各项目的子目录名。
pub(crate) const PROJECTS_DIR: &str = "projects";
/// 每个项目目录里的密钥文件、项目库及其 WAL 与共享内存文件。
pub(crate) const PROJECT_FILES: [&str; 4] = [
    "project.key",
    "project.db",
    "project.db-wal",
    "project.db-shm",
];

struct ProtectedDir {
    key: Vec<u8>,
    id: Option<FileId>,
}

/// 受保护的本机数据：数据目录、密钥目录（按路径与目录标识），以及主密钥、客户端记录、全局库、各项目的密钥与项目库文件
/// （按文件标识，硬链接形式的副本也会命中）。导入不得读取它们，也不得把它们当资料。
#[derive(Default)]
pub(crate) struct ProtectedSet {
    dirs: Vec<ProtectedDir>,
    files: Vec<FileId>,
}

impl fmt::Debug for ProtectedSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 不输出路径（红线 1）。
        f.debug_struct("ProtectedSet")
            .field("dirs", &self.dirs.len())
            .field("files", &self.files.len())
            .finish()
    }
}

impl ProtectedSet {
    /// 空集合（测试与没有受保护目录的场景）。
    #[cfg(test)]
    pub(crate) fn empty() -> Self {
        Self::default()
    }

    /// 由数据目录与密钥目录收集：目录本身，以及其中已知的密钥文件与库文件。目录或文件不存在就跳过，不报错。
    pub(crate) fn discover(data_dir: &Path, key_dir: &Path) -> Self {
        let mut set = Self::default();
        set.add_dir(data_dir);
        set.add_dir(key_dir);
        set.add_file(&key_dir.join(MASTER_KEY_FILE));
        set.add_file(&data_dir.join(CLIENT_RECORD_FILE));
        for name in GLOBAL_DB_FILES {
            set.add_file(&data_dir.join(name));
        }
        let projects = data_dir.join(PROJECTS_DIR);
        if let Ok(entries) = source::list_dir(&projects) {
            for entry in entries {
                if entry.meta.kind == EntryKind::Dir {
                    let dir = projects.join(&entry.name);
                    for name in PROJECT_FILES {
                        set.add_file(&dir.join(name));
                    }
                }
            }
        }
        set
    }

    /// 由项目目录（`<数据目录>/projects/<项目 ID>`）与密钥目录收集：数据目录取项目目录的上两级。
    /// 形状不符时（不应出现）把项目目录当数据目录，至少保护它与密钥目录。
    pub(crate) fn for_project(project_dir: &Path, key_dir: &Path) -> Self {
        let data_dir = project_dir
            .parent()
            .and_then(Path::parent)
            .unwrap_or(project_dir);
        Self::discover(data_dir, key_dir)
    }

    /// 加入一个受保护的目录（路径键取规范化后的形式，路径不必存在；标识取不到就只按路径）。
    pub(crate) fn add_dir(&mut self, dir: &Path) {
        self.dirs.push(ProtectedDir {
            key: path_key(&location::normalize(dir)),
            id: source::dir_identity(dir).ok(),
        });
    }

    /// 加入一个受保护的文件（取不到标识，多半是文件不存在，就跳过）。
    pub(crate) fn add_file(&mut self, file: &Path) {
        if let Ok(id) = source::path_identity(file) {
            self.files.push(id);
        }
    }

    /// 直接用路径键与标识构造（测试：验证“只按标识命中”的分支）。
    #[cfg(test)]
    pub(crate) fn from_parts(dirs: Vec<(Vec<u8>, Option<FileId>)>, files: Vec<FileId>) -> Self {
        Self {
            dirs: dirs
                .into_iter()
                .map(|(key, id)| ProtectedDir { key, id })
                .collect(),
            files,
        }
    }

    /// 没有任何受保护项。
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.dirs.is_empty() && self.files.is_empty()
    }

    /// 导入根（规范路径与标识）是否在受保护的目录之内，或与受保护的目录、文件是同一个标识。
    pub(crate) fn root_hit(&self, canonical: &Path, id: FileId) -> bool {
        let key = path_key(canonical);
        self.dirs
            .iter()
            .any(|dir| key_is_inside(&key, &dir.key) || dir.id == Some(id))
            || self.files.contains(&id)
    }

    /// 遍历时遇到的目录（规范路径）是否就是某个受保护的目录。导入根不在受保护目录之内，
    /// 所以后代里第一个落入其中的目录必定等于它，相等比较就够了。
    pub(crate) fn dir_path_hit(&self, canonical: &Path) -> bool {
        if self.dirs.is_empty() {
            return false;
        }
        let key = path_key(canonical);
        self.dirs.iter().any(|dir| dir.key == key)
    }

    /// 目录标识是否等于某个受保护的目录（路径不同而标识相同：bind mount、别名路径）。
    pub(crate) fn dir_id_hit(&self, id: FileId) -> bool {
        self.dirs.iter().any(|dir| dir.id == Some(id))
    }

    /// 文件标识是否等于某个受保护的文件（硬链接形式的副本也命中）。
    pub(crate) fn file_id_hit(&self, id: FileId) -> bool {
        self.files.contains(&id)
    }
}

// ---------------------------------------------------------------------------------------------
// 请求：解析（文本）
// ---------------------------------------------------------------------------------------------

/// 规范化请求（用来算 `request_key`，同时存进 `ing_batch_run.request`）。字段顺序固定。
#[derive(Serialize)]
struct CanonicalRequest<'a> {
    v: u32,
    roots: Vec<String>,
    source: Option<&'a str>,
    source_for: Vec<CanonicalSourceFor<'a>>,
    recursive: bool,
    depth: Option<u32>,
    include: &'a [String],
    exclude: &'a [String],
    allow_extensions: &'a [String],
    deny_extensions: &'a [String],
    max_size: Option<u64>,
    max_files: u64,
    skip_hidden: bool,
    cross_mounts: bool,
    on_duplicate: &'static str,
    /// `--no-streams`（ADR-0036 D67）：只在为真时写出，缺省请求的规范化 JSON 与切片 5 之前相同（中断的旧批次仍能续导）。
    #[serde(skip_serializing_if = "is_false")]
    no_streams: bool,
    /// `--read-as`（D201）：只在明写时写出，省略时规范化 JSON 与从前逐字节相同（中断的旧批次仍能续导）。
    #[serde(skip_serializing_if = "Option::is_none")]
    read_as: Option<&'static str>,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde 的 skip_serializing_if 只接受引用"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Serialize)]
struct CanonicalSourceFor<'a> {
    root: String,
    source: &'a str,
}

/// 校验后的请求：文本规则都已通过，还没有碰文件系统（除了取当前目录来绝对化根路径）。
pub(crate) struct ImportSpec {
    /// 绝对化后的根（用户给的形式），按给定顺序。
    roots: Vec<PathBuf>,
    /// 批次来源。
    batch_source: Option<String>,
    /// 按根覆盖的来源：`None` 没有覆盖；`Some(None)` 明确清空；`Some(Some(text))` 覆盖为 `text`。
    root_sources: Vec<Option<Option<String>>>,
    /// 过滤与遍历选项。
    pub(crate) filter: Filter,
    /// 重复处理。
    pub(crate) on_duplicate: DuplicatePolicy,
    /// 不续导，另起新批次。
    pub(crate) fresh: bool,
    /// 收入 NTFS 备用数据流（没有 `--no-streams`，ADR-0036 D67）。
    pub(crate) streams: bool,
    read_as: Option<ReadAs>,
    /// 报告里每种状态最多列出的条目数。
    pub(crate) max_items: u32,
    /// 并行读取线程数。
    pub(crate) io_threads: usize,
    /// 遍历的资源上界。
    pub(crate) limits: Limits,
    canonical: String,
}

impl fmt::Debug for ImportSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 不输出路径与来源（红线 1）。
        f.debug_struct("ImportSpec")
            .field("roots", &self.roots.len())
            .field("on_duplicate", &self.on_duplicate)
            .field("fresh", &self.fresh)
            .field("io_threads", &self.io_threads)
            .finish_non_exhaustive()
    }
}

/// 根文本校验失败的原因，对应写死的说明。
fn root_error_reason(error: source::RootError) -> &'static str {
    use source::RootError;
    match error {
        RootError::DeviceNamespace => {
            "导入根路径无效（invalid_root）：不接受设备命名空间的路径，请改用 \\\\?\\ 形式的普通路径"
        }
        RootError::AlternateStream => {
            "导入根路径无效（invalid_root）：路径含冒号（备用数据流），请改用 \\\\?\\ 形式或去掉冒号部分"
        }
        RootError::TrailingDotOrSpace => {
            "导入根路径无效（invalid_root）：末级以点或空格结尾，请改用 \\\\?\\ 形式"
        }
        RootError::ReservedName => {
            "导入根路径无效（invalid_root）：末级是保留设备名，请改用 \\\\?\\ 形式"
        }
        RootError::Nul => "导入根路径无效（invalid_root）：路径含 NUL 字符",
    }
}

/// 校验并绝对化一个根：先校验原始文本（`std::path::absolute` 会改写保留名与末尾的点），再绝对化。
pub(crate) fn absolutize_root(text: &str) -> Result<PathBuf, IngestError> {
    if text.is_empty() {
        return Err(usage("导入根路径无效（invalid_root）：路径为空"));
    }
    if text.contains('\0') {
        return Err(usage(root_error_reason(source::RootError::Nul)));
    }
    source::validate_root_text(OsStr::new(text))
        .map_err(|error| usage(root_error_reason(error)))?;
    std::path::absolute(Path::new(text))
        .map_err(|_| usage("导入根路径无效（invalid_root）：无法绝对化"))
}

impl ImportSpec {
    /// 解析并校验命令参数与有效配置。
    ///
    /// 命令行选项优先于配置：`exclude` 取并集，`skip_hidden` 取“或”，`max_size` 与 `max_files`、`on_duplicate` 命令行优先。
    pub(crate) fn parse(params: &ImportParams, config: &ImportConfig) -> Result<Self, IngestError> {
        Self::parse_with(params, config, CASE_INSENSITIVE_FS)
    }

    /// 同 [`ImportSpec::parse`]，大小写规则可指定（测试在任一平台验证两种规则）。
    pub(crate) fn parse_with(
        params: &ImportParams,
        config: &ImportConfig,
        case_insensitive: bool,
    ) -> Result<Self, IngestError> {
        // 根
        if params.paths.is_empty() {
            return Err(usage("没有给出要导入的路径"));
        }
        let roots = params
            .paths
            .iter()
            .map(|text| absolutize_root(text))
            .collect::<Result<Vec<_>, _>>()?;

        // 来源与按根覆盖
        let batch_source = match &params.source {
            Some(text) => normalize_source(text)?,
            None => None,
        };
        let root_keys: Vec<Vec<u8>> = roots
            .iter()
            .map(|root| path_key_with(&remove_dot_segments(root), case_insensitive))
            .collect();
        let mut root_sources: Vec<Option<Option<String>>> = vec![None; roots.len()];
        for entry in &params.source_for {
            let (index, text) = match_source_for(entry, &root_keys, case_insensitive)?;
            if root_sources[index].is_some() {
                return Err(usage("同一个导入根给了多个 --source-for 来源"));
            }
            root_sources[index] = Some(normalize_source(text)?);
        }

        // 数值与策略
        let max_items = params.max_items.unwrap_or(DEFAULT_MAX_ITEMS);
        if max_items > MAX_ITEMS_CAP {
            return Err(usage("max_items 超过上限 10000"));
        }
        // 值来自命令行还是配置要写进报错：来自配置的非法值（`config set` 只按类型校验，导入时才拒绝，既定设计）要让用户知道
        // 改哪个键，而不是去找一个自己并没有传的命令行参数。
        let max_files = match params.max_files {
            Some(0) => return Err(usage(MAX_FILES_CLI_ZERO)),
            Some(count) => u64::from(count),
            None if config.max_files == 0 => return Err(usage(MAX_FILES_CONFIG_ZERO)),
            None => config.max_files,
        };
        let max_size = match (&params.max_size, config.max_file_size_mb) {
            (Some(text), _) => Some(parse_size(text)?),
            (None, Some(mb)) => Some(
                mb.checked_mul(1024 * 1024)
                    .ok_or_else(|| usage(MAX_FILE_SIZE_MB_CONFIG_TOO_LARGE))?,
            ),
            (None, None) => None,
        };
        let on_duplicate = params.on_duplicate.unwrap_or(config.on_duplicate);
        let skip_hidden = params.skip_hidden || config.skip_hidden;
        // 给了深度就是要进入子目录：深度隐含递归。
        let recursive = params.recursive || params.depth.is_some();

        // 过滤
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list.dedup();
            list
        };
        let include = sorted(params.include.clone());
        let exclude = sorted(
            config
                .exclude
                .iter()
                .chain(&params.exclude)
                .cloned()
                .collect(),
        );
        let allow_extensions = sorted(
            config
                .allow_extensions
                .iter()
                .map(|text| normalize_extension(text))
                .collect::<Result<Vec<_>, _>>()?,
        );
        let deny_extensions = sorted(
            config
                .deny_extensions
                .iter()
                .map(|text| normalize_extension(text))
                .collect::<Result<Vec<_>, _>>()?,
        );
        let filter = Filter {
            recursive,
            depth: params.depth,
            skip_hidden,
            cross_mounts: params.cross_mounts,
            max_size,
            exclude: PatternSet::compile(&exclude, case_insensitive)?,
            include: PatternSet::compile(&include, case_insensitive)?,
            allow_extensions,
            deny_extensions,
        };

        // 规范化请求
        let mut source_for: Vec<CanonicalSourceFor<'_>> = root_sources
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                entry.as_ref().map(|text| CanonicalSourceFor {
                    root: roots[index].to_string_lossy().into_owned(),
                    source: text.as_deref().unwrap_or(""),
                })
            })
            .collect();
        source_for.sort_by(|a, b| a.root.cmp(&b.root));
        let canonical = serde_json::to_string(&CanonicalRequest {
            v: CANONICAL_VERSION,
            roots: roots
                .iter()
                .map(|root| root.to_string_lossy().into_owned())
                .collect(),
            source: batch_source.as_deref(),
            source_for,
            recursive,
            depth: params.depth,
            include: &include,
            exclude: &exclude,
            allow_extensions: &filter.allow_extensions,
            deny_extensions: &filter.deny_extensions,
            max_size,
            max_files,
            skip_hidden,
            cross_mounts: params.cross_mounts,
            on_duplicate: super::content::duplicate_policy_text(on_duplicate),
            no_streams: params.no_streams,
            read_as: params.read_as.map(ReadAs::as_str),
        })
        .map_err(|_| IngestError::Integrity {
            reason: "规范化请求无法序列化",
        })?;

        let available = std::thread::available_parallelism().map_or(1, |count| count.get());
        Ok(Self {
            roots,
            batch_source,
            root_sources,
            filter,
            on_duplicate,
            fresh: params.fresh,
            streams: !params.no_streams,
            read_as: params.read_as,
            max_items,
            io_threads: effective_io_threads(config.io_threads, available),
            limits: Limits::new(max_files),
            canonical,
        })
    }

    /// 规范化请求 JSON（含绝对路径，存进 `ing_batch_run.request`）。
    #[cfg(test)] // 流水线用解析后的计划上的同名方法，这个只有测试读
    pub(crate) fn canonical_json(&self) -> &str {
        &self.canonical
    }

    /// 解析根、去重、识别嵌套并做自身数据保护，得到可以遍历的计划。
    ///
    /// - 根在受保护的目录之内，或标识等于受保护的目录、文件：`Err(Denied(own_data))`，调用方在全局链记 `denied`；
    /// - 没有任何可用的根：`Err(NotFound)`；
    /// - 其余不可用的根保留为 [`RootOutcome::Unavailable`]，遍历时记为 `failed(not_found | permission_denied | …)`。
    pub(crate) fn resolve(self, protected: ProtectedSet) -> Result<ImportPlan, IngestError> {
        self.resolve_scoped(protected, None)
    }

    fn resolve_scoped(
        self,
        protected: ProtectedSet,
        allowed: Option<&[PathBuf]>,
    ) -> Result<ImportPlan, IngestError> {
        let mut seen: HashSet<FileId> = HashSet::new();
        let mut roots: Vec<Root> = Vec::new();
        for (index, given) in self.roots.iter().enumerate() {
            let source = match &self.root_sources[index] {
                Some(over) => over.clone(),
                None => self.batch_source.clone(),
            };
            let outcome = match source::resolve_root(given) {
                Ok(resolved) => {
                    if allowed.is_some_and(|dirs| {
                        !dirs.iter().any(|dir| root_contains(dir, &resolved.path))
                    }) {
                        return Err(root_denied());
                    }
                    if protected.root_hit(&resolved.path, resolved.id) {
                        return Err(IngestError::Denied {
                            error_class: codes::reason::OWN_DATA,
                        });
                    }
                    if !seen.insert(resolved.id) {
                        // 标识相同的根只保留第一个。
                        continue;
                    }
                    RootOutcome::Ready {
                        resolved,
                        inner: Vec::new(),
                    }
                }
                Err(error) => RootOutcome::Unavailable {
                    reason: io_reason(error.kind(), error.raw_os_error()),
                },
            };
            roots.push(Root {
                index,
                given: given.clone(),
                source,
                outcome,
            });
        }
        if !roots
            .iter()
            .any(|root| matches!(root.outcome, RootOutcome::Ready { .. }))
        {
            return Err(IngestError::NotFound {
                what: "可用的导入根",
            });
        }
        link_nested_roots(&mut roots);
        Ok(ImportPlan {
            category: None,
            tags: Vec::new(),
            given: self.roots,
            roots,
            filter: self.filter,
            on_duplicate: self.on_duplicate,
            batch_source: self.batch_source,
            fresh: self.fresh,
            streams: self.streams && allowed.is_none(),
            read_as: self.read_as,
            scoped: allowed.is_some(),
            max_items: self.max_items,
            io_threads: self.io_threads,
            limits: self.limits,
            protected,
            canonical: self.canonical,
        })
    }
}

/// `--source-for` 的一项：对值里每个 `=` 的位置，左半绝对化后与某个给定根相同才算，取最长的匹配
/// （路径里本身含 `=` 时靠它区分）；没有匹配是 `USAGE`。返回根的序号与来源文本。
pub(crate) fn match_source_for<'a>(
    entry: &'a str,
    root_keys: &[Vec<u8>],
    case_insensitive: bool,
) -> Result<(usize, &'a str), IngestError> {
    let mut best: Option<(usize, usize)> = None;
    for (position, _) in entry.match_indices('=') {
        let left = &entry[..position];
        if left.is_empty() {
            continue;
        }
        let Some(key) = lexical_root_key(left, case_insensitive) else {
            continue;
        };
        if let Some(index) = root_keys.iter().position(|root| *root == key) {
            // 位置递增，后面的匹配更长，覆盖前面的。
            best = Some((index, position));
        }
    }
    match best {
        Some((index, position)) => Ok((index, &entry[position + 1..])),
        None => Err(usage(
            "--source-for 的写法是 <路径>=<来源>，且路径必须是给定的某个导入根",
        )),
    }
}

// ---------------------------------------------------------------------------------------------
// 请求：解析后的根与计划
// ---------------------------------------------------------------------------------------------

/// 落在外层目录根之内的另一个根：外层遍历到它时直接跳过（由它自己的遍历导入）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InnerRoot {
    /// 它所在目录的路径键。
    pub(crate) parent_key: Vec<u8>,
    /// 它自己的名称（小写化规则同路径键）。
    pub(crate) name_key: Vec<u8>,
}

/// 一个根的解析结果。
pub(crate) enum RootOutcome {
    /// 可用：规范路径、标识与种类；`inner` 是落在它之内的其他根。
    Ready {
        resolved: ResolvedRoot,
        inner: Vec<InnerRoot>,
    },
    /// 不可用（不存在、无权读取等）：遍历时记为 `failed(reason)`。
    Unavailable { reason: &'static str },
}

/// 去重之后的一个导入根。
pub(crate) struct Root {
    /// 在给定列表里的位置（去重前）。
    pub(crate) index: usize,
    /// 用户给的绝对路径（出处 `abs_path` 保留这个形式，加相对路径）。
    pub(crate) given: PathBuf,
    /// 这个根及其下文件的有效来源（按根覆盖，否则批次来源；嵌套根取自己的，不继承外层的）。
    pub(crate) source: Option<String>,
    /// 解析结果。
    pub(crate) outcome: RootOutcome,
}

impl fmt::Debug for Root {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Root")
            .field("index", &self.index)
            .field("ready", &matches!(self.outcome, RootOutcome::Ready { .. }))
            .finish_non_exhaustive()
    }
}

/// 识别嵌套：某个可用根的规范路径落在另一个可用目录根之内（且不是同一个）时，记进外层的 `inner`。
fn link_nested_roots(roots: &mut [Root]) {
    let keys: Vec<Option<(Vec<u8>, bool)>> = roots
        .iter()
        .map(|root| match &root.outcome {
            RootOutcome::Ready { resolved, .. } => {
                Some((path_key(&resolved.path), resolved.kind == EntryKind::Dir))
            }
            RootOutcome::Unavailable { .. } => None,
        })
        .collect();
    for outer in 0..roots.len() {
        let Some((outer_key, true)) = &keys[outer] else {
            continue;
        };
        let mut found: Vec<InnerRoot> = Vec::new();
        for (inner, entry) in keys.iter().enumerate() {
            let Some((inner_key, _)) = entry else {
                continue;
            };
            if inner == outer || inner_key == outer_key || !key_is_inside(inner_key, outer_key) {
                continue;
            }
            let RootOutcome::Ready { resolved, .. } = &roots[inner].outcome else {
                continue;
            };
            let (Some(parent), Some(name)) = (resolved.path.parent(), resolved.path.file_name())
            else {
                continue;
            };
            found.push(InnerRoot {
                parent_key: path_key(parent),
                name_key: path_key(Path::new(name)),
            });
        }
        if let RootOutcome::Ready { inner, .. } = &mut roots[outer].outcome {
            *inner = found;
        }
    }
}

/// 可以遍历的导入计划。
pub(crate) struct ImportPlan {
    /// 给定的全部根（去重之前，绝对化后的形式），按给定顺序。
    pub(crate) given: Vec<PathBuf>,
    /// 去重后的根，按给定顺序。
    pub(crate) roots: Vec<Root>,
    /// 过滤与遍历选项。
    pub(crate) filter: Filter,
    /// 重复处理。
    pub(crate) on_duplicate: DuplicatePolicy,
    /// 批次来源（没有按根覆盖时每个根取它）。
    pub(crate) batch_source: Option<String>,
    /// 不续导，另起新批次。
    pub(crate) fresh: bool,
    /// 收入 NTFS 备用数据流（没有 `--no-streams`，ADR-0036 D67；非 Windows 上没有流，开关无效果）。
    pub(crate) streams: bool,
    /// 用户指定的读法（D201）；没有给为 `None`，不动资料已存的选择。
    pub(crate) read_as: Option<ReadAs>,
    /// 对 MCP 逐次验证源路径，不读取备用数据流。
    pub(crate) scoped: bool,
    /// 报告里每种状态最多列出的条目数。
    pub(crate) max_items: u32,
    /// 并行读取线程数。
    pub(crate) io_threads: usize,
    /// 遍历的资源上界。
    pub(crate) limits: Limits,
    /// 受保护的本机数据。
    pub(crate) protected: ProtectedSet,
    canonical: String,
    pub(crate) category: Option<String>,
    pub(crate) tags: Vec<String>,
}

impl fmt::Debug for ImportPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportPlan")
            .field("roots", &self.roots.len())
            .field("on_duplicate", &self.on_duplicate)
            .field("io_threads", &self.io_threads)
            .finish_non_exhaustive()
    }
}

impl ImportPlan {
    /// 规范化请求 JSON（存进 `ing_batch_run.request`）。
    pub(crate) fn canonical_json(&self) -> &str {
        &self.canonical
    }

    /// 请求的键（设计第 3 节）：规范化请求 JSON 的 HMAC，判断“同一个导入请求”。
    pub(crate) fn request_key(&self, ids: &HmacIds) -> Result<String, IngestError> {
        super::content::request_key(ids, self.canonical.as_bytes())
    }

    /// 给定的全部根（去重之前，用户给的绝对形式）的展示文本，按给定顺序：批次信息的 `roots`。
    pub(crate) fn root_texts(&self) -> Vec<String> {
        self.given
            .iter()
            .map(|given| source::display(given).0)
            .collect()
    }
}

/// 一步到位：校验请求、解析根、做自身数据保护。`protected` 由调用方按数据目录与密钥目录收集（[`ProtectedSet::discover`]）。
pub(crate) fn prepare(
    request: &ImportRequest,
    protected: ProtectedSet,
) -> Result<ImportPlan, IngestError> {
    let category = request.params.category.as_deref();
    let tags = crate::modules::classify::validate(category, &request.params.tag)
        .map_err(|reason| IngestError::Usage { reason })?;
    let spec = ImportSpec::parse(&request.params, &request.config)?;
    let mut plan = match &request.allowed_roots {
        Some(roots) => spec.resolve_scoped(protected, Some(roots))?,
        None => spec.resolve(protected)?,
    };
    if category.is_some() || !tags.is_empty() {
        let mut identity: serde_json::Value =
            serde_json::from_str(&plan.canonical).map_err(|_| IngestError::Integrity {
                reason: "导入请求无法序列化",
            })?;
        identity["classification"] = serde_json::json!({"category": category, "tags": tags});
        identity.sort_all_objects();
        plan.canonical = identity.to_string();
    }
    plan.category = category.map(str::to_owned);
    plan.tags = tags;
    Ok(plan)
}

fn root_denied() -> IngestError {
    IngestError::Denied {
        error_class: "mcp_root_denied",
    }
}

/// 配置根使用绝对目录，保存实际的规范路径供后续打开时检查。
pub(crate) fn allowed_roots(paths: &[String]) -> Result<Vec<PathBuf>, IngestError> {
    paths
        .iter()
        .map(|text| {
            let path = Path::new(text);
            if !is_local_absolute(path) || source::validate_root_text(path.as_os_str()).is_err() {
                return Err(root_denied());
            }
            let dir = source::resolve_root(path).map_err(|_| root_denied())?;
            if dir.kind != source::EntryKind::Dir || !is_local_absolute(&dir.path) {
                return Err(root_denied());
            }
            Ok(dir.path)
        })
        .collect()
}

fn is_local_absolute(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        path.is_absolute()
            && matches!(
                path.components().next(),
                Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
            )
    }
    #[cfg(not(windows))]
    path.is_absolute()
}

/// 在受理异步请求之前拒绝越界根；执行时再按实际规范路径复核。
///
/// 允许的根由 [`allowed_roots`] 取成最终路径（Windows 上是长名、带 `\\?\` 前缀、磁盘上的大小写），给的路径也先取同一种
/// 形式再比较：直接拿用户写的文本比，8.3 短名（如 `RUNNER~1`）、没有前缀的写法都会把根之内的路径误判为越界。
pub(crate) fn check_allowed_roots(
    paths: &[String],
    allowed: &[PathBuf],
    locations: &crate::Locations,
) -> Result<(), IngestError> {
    let protected = ProtectedSet::discover(&locations.data_dir.path, &locations.key_dir.path);
    check_scoped_paths(paths, allowed, &protected)
}

/// [`check_allowed_roots`] 的主体，受保护集合由调用方给（测试直接构造）。
pub(crate) fn check_scoped_paths(
    paths: &[String],
    allowed: &[PathBuf],
    protected: &ProtectedSet,
) -> Result<(), IngestError> {
    for text in paths {
        let path = Path::new(text);
        if !is_local_absolute(path)
            || path
                .components()
                .any(|part| part == std::path::Component::ParentDir)
        {
            return Err(root_denied());
        }
        source::validate_root_text(path.as_os_str()).map_err(|_| root_denied())?;
        let resolved = source::resolve_root(path).ok();
        let effective = match &resolved {
            Some(resolved) => resolved.path.clone(),
            None => final_form_of_missing(path),
        };
        if !allowed.iter().any(|dir| root_contains(dir, &effective)) {
            return Err(root_denied());
        }
        if let Some(resolved) = resolved
            && protected.root_hit(&resolved.path, resolved.id)
        {
            return Err(root_denied());
        }
    }
    Ok(())
}

/// 不存在（或打不开）的路径的最终形式：最近一个能解析的祖先取最终路径，再接上其余的段；没有能解析的祖先时原样返回。
/// 只用于受理前的预检，执行时这样的根解析失败，不会读到任何东西。
fn final_form_of_missing(path: &Path) -> PathBuf {
    for ancestor in path.ancestors().skip(1) {
        if let Ok(resolved) = source::resolve_root(ancestor)
            && let Ok(rest) = path.strip_prefix(ancestor)
        {
            return resolved.path.join(rest);
        }
    }
    path.to_path_buf()
}

/// 最终路径 `path` 是否就是允许的根 `dir` 或在它之内：去掉 `\\?\` 前缀后按路径组件比较（`C:\ab` 不在 `C:\a` 之内）。
/// 两边都是同一个系统调用给出的最终路径（磁盘上的大小写），所以逐字比较；不放宽大小写，
/// 免得在区分大小写的目录里把只差大小写的另一个目录当成根之内。
pub(crate) fn root_contains(dir: &Path, path: &Path) -> bool {
    key_is_inside(&path_key_with(path, false), &path_key_with(dir, false))
}
