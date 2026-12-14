//! 遍历与过滤（设计 6.2；ING-001、002、007、010、011）。
//!
//! [`Walker`] 是迭代式深度优先遍历（显式栈，不递归），按导入根的给定顺序、目录内按文件名的 `as_encoded_bytes()` 排序，
//! 产出带判定的 [`WalkItem`]：要读取的文件（[`Decision::Read`]）、被跳过的条目（[`Decision::Skip`]，带原因码）、
//! 失败的条目（[`Decision::Fail`]，带原因码）。目录本身进入时不产出条目。遍历序号 `ordinal` 从 0 起连续递增，
//! 流水线据此严格按序提交，“首次出现”与线程调度无关。
//!
//! 本文件只经 `clairmap_platform::source`（`list_dir_capped`、`dir_identity`、`fs_kind`）访问文件系统：不出现 `std::fs`、
//! `File`、`OpenOptions` 与 `Path` 的文件系统方法（xtask R11）。根的解析在 `request.rs`，文件内容的读取在 `file.rs`。
//!
//! # 判定表（自上而下，第一条命中即产生条目）
//!
//! | 顺序 | 条件 | 结果 |
//! |---|---|---|
//! | 0 | 路径超过 [`MAX_PATH_STORED`](super::MAX_PATH_STORED)；读不到元数据 | skipped `path_too_long`；failed |
//! | 1 | 目录等于受保护的目录（路径或标识） | skipped `own_data` |
//! | 2 | Windows 的 `System Volume Information`、`$RECYCLE.BIN` | skipped `system_folder` |
//! | 3 | 符号链接、联接点等名称代理 | skipped `symlink`（entry=link） |
//! | 4 | 云占位（读取会联网下载） | skipped `cloud_placeholder` |
//! | 5 | 未知重解析点 | skipped `reparse_point`（透明类按普通文件处理） |
//! | 6 | 特殊文件（FIFO、套接字、设备） | skipped `special_file` |
//! | 7 | Unix 目录：跨文件系统（未加 `--cross-mounts`）；伪文件系统 | skipped `other_filesystem`、`pseudo_filesystem` |
//! | 8 | 目录标识等于某个祖先（bind mount 环） | skipped `loop` |
//! | 9 | 隐藏且 `skip_hidden` | skipped `hidden` |
//! | 10 | 目录：不递归；超深 | skipped `not_recursive`、`too_deep` |
//! | 11 | 匹配 exclude | skipped `excluded` |
//! | 12 | 给了 include 而文件不匹配（目录始终进入） | skipped `not_included` |
//! | 13 | 扩展名名单 | skipped `extension_denied`、`extension_not_allowed` |
//! | 14 | 文件大小超过上限 | skipped `too_large` |
//!
//! 目录里枚举到的保留设备名（`CON`、`NUL` 等）是真实文件，经 `\\?\` 路径当普通文件导入；用户把它们作为根传入则在 `request.rs` 被拒。
//! 落在另一个导入根之内的根在外层遍历里被静默跳过（由内层根自己导入，同一路径只有一个条目）。
//!
//! # 计数与上界
//!
//! - `files_seen`：文件与链接条目（含被跳过与失败的），加上失败的目录与不可用的根；它等于最终的
//!   `imported + duplicate + skipped（文件与链接） + failed`；
//! - `dirs_skipped`：被整棵跳过的目录；
//! - 被跳过的条目最多持久化 [`Limits::skipped_items_cap`] 条（文件与链接、目录各自计），超出的只计数：
//!   `omitted_skipped_files`、`omitted_skipped_dirs`，这些条目不占遍历序号（序号保持连续）；续导重走目录时重新判定；
//! - 文件数达到 `max_files` 后再遇到文件就停止枚举，`limits_hit = too_many_files`；
//! - 单个目录条目数超过 `max_dir_entries`：该目录整个 `skipped(dir_too_large)`，其余继续。
//!
//! 条目里的路径与名称是不可信文本：`WalkItem` 的 `Debug` 不输出它们。

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};

use clairmap_contracts::ingest::codes::{self, reason};
use clairmap_platform::source::{self, DirEntryInfo, EntryKind, FileId, FsKind, SourceMeta};

use super::content::{ItemIds, file_item_ids};
use super::error::IngestError;
use super::file::io_reason;
use super::request::{ImportPlan, Limits, RootOutcome, path_key};
use crate::infra::ids::HmacIds;

/// 条目的种类：对应 `ing_item.entry`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryType {
    /// 文件（含特殊文件、云占位等不是目录也不是链接的条目）。
    File,
    /// 目录。
    Dir,
    /// 符号链接、联接点等名称代理。
    Link,
}

impl EntryType {
    /// 契约里的字符串（[`codes::entry`]）。
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::File => codes::entry::FILE,
            Self::Dir => codes::entry::DIR,
            Self::Link => codes::entry::LINK,
        }
    }
}

/// 对一个条目的处理决定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    /// 要读取的普通文件（交给 `file.rs`）。
    Read,
    /// 跳过，带原因码（[`codes::reason`] 的 `skipped` 一类）。
    Skip(&'static str),
    /// 失败，带原因码（`failed` 一类）：不可读的目录、读不到元数据、不可用的根。
    Fail(&'static str),
}

/// 条目路径的展示形式（不可信文本，只存进加密库，显示前须转义）。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ItemText {
    /// 绝对路径的展示形式（用户给的根形式加相对路径，去掉 Windows 的 `\\?\` 前缀；有损转换）。
    pub(crate) abs: String,
    /// 绝对路径有损时的无损字节（Unix 原始字节，Windows WTF-8）。
    pub(crate) abs_raw: Option<Vec<u8>>,
    /// 相对导入根的路径（`/` 分隔，有损转换）；根本身是文件时为 `None`。
    pub(crate) rel: Option<String>,
    /// 文件名（有损转换）。
    pub(crate) name: String,
}

/// 遍历产出的一个条目。
pub(crate) struct WalkItem {
    /// 遍历序号，从 0 起连续递增。
    pub(crate) ordinal: u64,
    /// 所属根在 [`ImportPlan::roots`] 里的下标（取来源与 `method`）。
    pub(crate) root: usize,
    /// 条目种类。
    pub(crate) entry: EntryType,
    /// 出处的导入方式：根本身是文件 `file`，目录根之下 `folder`。
    pub(crate) method: &'static str,
    /// 处理决定。
    pub(crate) decision: Decision,
    /// 枚举时的元数据（长度、时间、隐藏等）；读取时以打开后的句柄为准。
    pub(crate) meta: SourceMeta,
    /// 打开文件用的路径：规范根加相对名（Windows 是 `\\?\` 形式）。
    pub(crate) fs_path: PathBuf,
    /// 出处里的绝对路径：用户给的根形式加相对名。它的编码字节是出处 ID 的输入。
    pub(crate) abs_path: PathBuf,
    /// 展示形式。
    pub(crate) shown: ItemText,
}

/// 一个窗口条目除路径文本之外的固定开销估算（字节）：结构体本身、元数据、ID、结果与排队的指针。
const WINDOW_ITEM_BASE_BYTES: usize = 1024;

impl WalkItem {
    /// 这个条目占重排窗口的估算字节数：几份路径文本（打开用的、出处用的、展示用的绝对路径、无损字节、相对路径与文件名）的长度之和，
    /// 加一个固定开销。窗口按它限界，路径长时窗口里的条目数自动变少（见 [`WINDOW_BYTES`](super::WINDOW_BYTES)）。
    pub(crate) fn window_cost(&self) -> usize {
        WINDOW_ITEM_BASE_BYTES
            + self.fs_path.as_os_str().len()
            + self.abs_path.as_os_str().len()
            + self.shown.abs.len()
            + self.shown.abs_raw.as_ref().map_or(0, Vec::len)
            + self.shown.rel.as_ref().map_or(0, String::len)
            + self.shown.name.len()
    }

    /// 出处 ID 与条目键：由批次 ID 与绝对路径的编码字节派生（续导幂等）。
    pub(crate) fn item_ids(&self, ids: &HmacIds, batch_id: &str) -> Result<ItemIds, IngestError> {
        file_item_ids(ids, batch_id, self.abs_path.as_os_str().as_encoded_bytes())
    }
}

impl fmt::Debug for WalkItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 不输出路径与名称（红线 1）。
        f.debug_struct("WalkItem")
            .field("ordinal", &self.ordinal)
            .field("root", &self.root)
            .field("entry", &self.entry)
            .field("decision", &self.decision)
            .finish_non_exhaustive()
    }
}

/// 遍历的汇总（遍历结束后读取；进行中也可以读到当前值）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct WalkSummary {
    /// 枚举到的文件数（定义见模块文档）。
    pub(crate) files_seen: u64,
    /// 被整棵跳过的目录数（含超出持久化上限而没有产出条目的）。
    pub(crate) dirs_skipped: u64,
    /// 超出持久化上限、没有产出条目的被跳过的文件与链接数；它们属于 `skipped` 与 `omitted_skipped`。
    pub(crate) omitted_skipped_files: u64,
    /// 超出持久化上限、没有产出条目的被跳过的目录数；它们已计入 `dirs_skipped`。
    pub(crate) omitted_skipped_dirs: u64,
    /// 其中因为没有加 `--recursive` 而没有进入的（`not_recursive`）：命令层据此建议加 `--recursive`，不依赖报告里列了哪些条目。
    pub(crate) omitted_not_recursive_dirs: u64,
    /// 命中了文件数上限：枚举到此为止（`too_many_files`）。
    pub(crate) too_many_files: bool,
}

impl WalkSummary {
    /// 命中的限额（`limits_hit`）。
    pub(crate) fn limits_hit(&self) -> Vec<&'static str> {
        if self.too_many_files {
            vec![codes::limit::TOO_MANY_FILES]
        } else {
            Vec::new()
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 纯函数：判定的各个零件（所有平台可测）
// ---------------------------------------------------------------------------------------------

/// Windows 的系统目录名（不区分大小写）：`System Volume Information`、`$RECYCLE.BIN`。
pub(crate) fn is_system_folder_name(name: &OsStr) -> bool {
    let text = name.to_string_lossy();
    text.eq_ignore_ascii_case("System Volume Information")
        || text.eq_ignore_ascii_case("$RECYCLE.BIN")
}

/// 目录标识是否等于祖先栈里的某一个（bind mount 环）。栈是从导入根到父目录的标识，比较是 O(深度)。
pub(crate) fn is_ancestor_loop<'a>(
    mut ancestors: impl Iterator<Item = &'a FileId>,
    id: &FileId,
) -> bool {
    ancestors.any(|ancestor| ancestor == id)
}

/// Unix 目录的文件系统闸门（设计 6.2 第 7 行）：与根不在同一文件系统且未开 `--cross-mounts` 是 `other_filesystem`；
/// 伪文件系统无论如何都是 `pseudo_filesystem`。`check_volume` 为假（Windows）时不比较卷。
pub(crate) fn filesystem_gate(
    check_volume: bool,
    cross_mounts: bool,
    root_volume: u64,
    dir_volume: u64,
    kind: FsKind,
) -> Option<&'static str> {
    if check_volume && !cross_mounts && root_volume != dir_volume {
        return Some(reason::OTHER_FILESYSTEM);
    }
    (kind == FsKind::Pseudo).then_some(reason::PSEUDO_FILESYSTEM)
}

/// 路径的长度（Windows 为 UTF-16 单元，Unix 为字节），与 [`Limits::max_path_units`] 同一单位。
pub(crate) fn path_units(path: &Path) -> usize {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str().encode_wide().count()
    }
    #[cfg(not(windows))]
    {
        path.as_os_str().as_encoded_bytes().len()
    }
}

/// 把展示文本截到至多 `max_bytes` 字节（在字符边界上），超长路径的条目只存前缀。
pub(crate) fn truncate_text(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

const fn unreadable_meta() -> SourceMeta {
    SourceMeta {
        kind: EntryKind::Special,
        len: 0,
        modified_ms: None,
        created_ms: None,
        hidden: false,
        system: false,
        transparent: false,
    }
}

// ---------------------------------------------------------------------------------------------
// 遍历器
// ---------------------------------------------------------------------------------------------

/// 栈上的一层目录。
struct Frame {
    root: usize,
    /// 目录的规范路径（打开用）。
    fs: PathBuf,
    /// 目录的绝对路径（出处用）。
    abs: PathBuf,
    /// 相对导入根的路径；根目录为空。
    rel: String,
    /// 深度，导入根为 0。
    depth: usize,
    id: FileId,
    kind: FsKind,
    entries: std::vec::IntoIter<DirEntryInfo>,
    /// 直接位于这个目录里的其他导入根的名称键：遍历到它们时静默跳过。
    inner: Vec<Vec<u8>>,
}

/// 对一个子条目判定的结果。
enum Verdict {
    /// 产出一个条目。
    Item(EntryType, Decision),
    /// 进入这个目录（标识与文件系统类别用来入栈）。
    Enter { id: FileId, kind: FsKind },
}

/// 迭代式深度优先遍历。见模块文档。
pub(crate) struct Walker<'a> {
    plan: &'a ImportPlan,
    next_root: usize,
    stack: Vec<Frame>,
    queue: VecDeque<WalkItem>,
    ordinal: u64,
    summary: WalkSummary,
    skipped_files_kept: u64,
    skipped_dirs_kept: u64,
    stopped: bool,
    /// 当前根的卷（设备）号：判断是否跨文件系统。
    root_volume: u64,
    depth_limit: usize,
}

impl<'a> Walker<'a> {
    /// 从第一个根开始遍历。
    pub(crate) fn new(plan: &'a ImportPlan) -> Self {
        Self {
            plan,
            next_root: 0,
            stack: Vec::new(),
            queue: VecDeque::new(),
            ordinal: 0,
            summary: WalkSummary::default(),
            skipped_files_kept: 0,
            skipped_dirs_kept: 0,
            stopped: false,
            root_volume: 0,
            depth_limit: plan.filter.depth_limit(&plan.limits),
        }
    }

    /// 当前的汇总（遍历结束后是最终值）。
    pub(crate) fn summary(&self) -> WalkSummary {
        self.summary
    }

    fn limits(&self) -> &Limits {
        &self.plan.limits
    }

    fn list_dir(&self, path: &Path) -> std::io::Result<Option<Vec<DirEntryInfo>>> {
        let verify = || -> std::io::Result<()> {
            if self.plan.scoped && source::resolve_root(path)?.path != path {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            Ok(())
        };
        verify()?;
        let entries = source::list_dir_capped(path, self.limits().max_dir_entries)?;
        verify()?;
        Ok(entries)
    }

    /// 产出一个条目（或因持久化上限只计数）。
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        root: usize,
        entry: EntryType,
        method: &'static str,
        decision: Decision,
        meta: SourceMeta,
        fs_path: PathBuf,
        abs_path: PathBuf,
        rel: Option<String>,
        name: &OsStr,
    ) {
        match (entry, decision) {
            (EntryType::Dir, Decision::Skip(_)) => self.summary.dirs_skipped += 1,
            (EntryType::Dir, Decision::Fail(_)) => self.summary.files_seen += 1,
            (EntryType::Dir, Decision::Read) => {}
            (_, _) => self.summary.files_seen += 1,
        }
        if matches!(decision, Decision::Skip(_)) {
            let cap = self.limits().skipped_items_cap;
            let (kept, omitted) = if entry == EntryType::Dir {
                (
                    &mut self.skipped_dirs_kept,
                    &mut self.summary.omitted_skipped_dirs,
                )
            } else {
                (
                    &mut self.skipped_files_kept,
                    &mut self.summary.omitted_skipped_files,
                )
            };
            if *kept >= cap {
                *omitted += 1;
                if entry == EntryType::Dir && decision == Decision::Skip(reason::NOT_RECURSIVE) {
                    self.summary.omitted_not_recursive_dirs += 1;
                }
                return;
            }
            *kept += 1;
        }
        let (mut abs_text, abs_raw) = source::display(&abs_path);
        truncate_text(&mut abs_text, self.limits().max_path_units);
        let ordinal = self.ordinal;
        self.ordinal += 1;
        self.queue.push_back(WalkItem {
            ordinal,
            root,
            entry,
            method,
            decision,
            meta,
            fs_path,
            abs_path,
            shown: ItemText {
                abs: abs_text,
                abs_raw,
                rel,
                name: name.to_string_lossy().into_owned(),
            },
        });
    }

    /// 文件（含特殊文件等）与链接的条目共用的限额检查：文件数到上限就停止枚举。返回是否可以继续产出。
    fn admit_file(&mut self) -> bool {
        if self.summary.files_seen >= self.limits().max_files {
            self.summary.too_many_files = true;
            self.stopped = true;
            return false;
        }
        true
    }

    /// 文件的过滤判定（表中第 9、11–14 行），目录以外的条目共用；根文件也用它。
    fn file_filter_reason(
        &self,
        name: &OsStr,
        name_text: &str,
        rel: &str,
        meta: &SourceMeta,
    ) -> Option<&'static str> {
        let filter = &self.plan.filter;
        if meta.hidden && filter.skip_hidden {
            return Some(reason::HIDDEN);
        }
        if filter.excluded(name_text, rel) {
            return Some(reason::EXCLUDED);
        }
        if filter.not_included(name_text, rel) {
            return Some(reason::NOT_INCLUDED);
        }
        if let Some(code) = filter.extension_verdict(name) {
            return Some(code);
        }
        if filter.max_size.is_some_and(|max| meta.len > max) {
            return Some(reason::TOO_LARGE);
        }
        None
    }

    /// 开始下一个根。
    fn start_root(&mut self) {
        let index = self.next_root;
        self.next_root += 1;
        let plan = self.plan;
        let root = &plan.roots[index];
        let given = root.given.clone();
        let method = codes::method::FILE;
        let resolved = match &root.outcome {
            RootOutcome::Unavailable { reason: code } => {
                let name = given.file_name().unwrap_or_default().to_os_string();
                self.push(
                    index,
                    EntryType::File,
                    method,
                    Decision::Fail(code),
                    unreadable_meta(),
                    given.clone(),
                    given,
                    None,
                    &name,
                );
                return;
            }
            RootOutcome::Ready { resolved, .. } => resolved,
        };
        if resolved.kind == EntryKind::Dir {
            self.start_dir_root(index, resolved, &given);
            return;
        }
        let name = resolved.path.file_name().unwrap_or_default().to_os_string();
        let name_text = name.to_string_lossy().into_owned();
        let (entry, decision) = match resolved.kind {
            EntryKind::File => {
                let decision = if path_units(&given) > self.limits().max_path_units {
                    Decision::Skip(reason::PATH_TOO_LONG)
                } else {
                    match self.file_filter_reason(&name, &name_text, &name_text, &resolved.meta) {
                        Some(code) => Decision::Skip(code),
                        None => Decision::Read,
                    }
                };
                (EntryType::File, decision)
            }
            EntryKind::Symlink => (EntryType::Link, Decision::Skip(reason::SYMLINK)),
            EntryKind::CloudPlaceholder => {
                (EntryType::File, Decision::Skip(reason::CLOUD_PLACEHOLDER))
            }
            EntryKind::ReparsePoint => (EntryType::File, Decision::Skip(reason::REPARSE_POINT)),
            EntryKind::Special | EntryKind::Dir => {
                (EntryType::File, Decision::Skip(reason::SPECIAL_FILE))
            }
        };
        if !self.admit_file() {
            return;
        }
        self.push(
            index,
            entry,
            method,
            decision,
            resolved.meta,
            resolved.path.clone(),
            given,
            None,
            &name,
        );
    }

    /// 开始一个目录根：伪文件系统与枚举失败按条目记，否则入栈。
    fn start_dir_root(&mut self, index: usize, resolved: &source::ResolvedRoot, given: &Path) {
        let name = resolved.path.file_name().unwrap_or_default().to_os_string();
        let method = codes::method::FILE;
        let item = |walker: &mut Self, decision: Decision| {
            walker.push(
                index,
                EntryType::Dir,
                method,
                decision,
                resolved.meta,
                resolved.path.clone(),
                given.to_path_buf(),
                None,
                &name,
            );
        };
        if path_units(given) > self.limits().max_path_units {
            return item(self, Decision::Skip(reason::PATH_TOO_LONG));
        }
        self.root_volume = resolved.id.volume();
        let kind = source::fs_kind(&resolved.path).unwrap_or(FsKind::Regular);
        if kind == FsKind::Pseudo {
            return item(self, Decision::Skip(reason::PSEUDO_FILESYSTEM));
        }
        match self.list_dir(&resolved.path) {
            Ok(Some(entries)) => {
                let inner = self.inner_names(index, &resolved.path);
                self.stack.push(Frame {
                    root: index,
                    fs: resolved.path.clone(),
                    abs: given.to_path_buf(),
                    rel: String::new(),
                    depth: 0,
                    id: resolved.id,
                    kind,
                    entries: entries.into_iter(),
                    inner,
                });
            }
            Ok(None) => item(self, Decision::Skip(reason::DIR_TOO_LARGE)),
            Err(error) => item(
                self,
                Decision::Fail(io_reason(error.kind(), error.raw_os_error())),
            ),
        }
    }

    /// 直接位于 `dir` 里的其他导入根的名称键（遍历到它们时静默跳过）。
    fn inner_names(&self, root: usize, dir: &Path) -> Vec<Vec<u8>> {
        let RootOutcome::Ready { inner, .. } = &self.plan.roots[root].outcome else {
            return Vec::new();
        };
        if inner.is_empty() {
            return Vec::new();
        }
        let key = path_key(dir);
        inner
            .iter()
            .filter(|candidate| candidate.parent_key == key)
            .map(|candidate| candidate.name_key.clone())
            .collect()
    }

    /// 处理栈顶目录的下一个条目。
    fn step(&mut self, entry: DirEntryInfo) {
        let DirEntryInfo {
            name,
            meta,
            meta_error,
        } = entry;
        let (root, depth, rel, fs_path, abs_path, parent, skipped_inner) = {
            let Some(frame) = self.stack.last() else {
                return;
            };
            let name_text = name.to_string_lossy();
            let rel = if frame.rel.is_empty() {
                name_text.to_string()
            } else {
                format!("{}/{}", frame.rel, name_text)
            };
            let skipped_inner =
                !frame.inner.is_empty() && frame.inner.contains(&path_key(Path::new(&name)));
            (
                frame.root,
                frame.depth,
                rel,
                frame.fs.join(&name),
                frame.abs.join(&name),
                (frame.id, frame.kind),
                skipped_inner,
            )
        };
        if skipped_inner {
            // 它是另一个导入根，由那个根自己的遍历导入。
            return;
        }
        let name_text = name.to_string_lossy().into_owned();
        let method = codes::method::FOLDER;
        let (entry_type, verdict) = match self.judge(
            &name, &name_text, &rel, &meta, meta_error, &fs_path, &abs_path, depth, parent,
        ) {
            Verdict::Item(entry_type, decision) => (entry_type, decision),
            Verdict::Enter { id, kind } => {
                self.enter(
                    root,
                    &fs_path,
                    &abs_path,
                    rel,
                    depth + 1,
                    (id, kind),
                    &name,
                    &meta,
                );
                return;
            }
        };
        if entry_type != EntryType::Dir && !self.admit_file() {
            return;
        }
        self.push(
            root,
            entry_type,
            method,
            verdict,
            meta_for_item(&meta, meta_error),
            fs_path,
            abs_path,
            Some(rel),
            &name,
        );
    }

    /// 自上而下套判定表（设计 6.2）。
    #[allow(clippy::too_many_arguments)]
    fn judge(
        &self,
        name: &OsStr,
        name_text: &str,
        rel: &str,
        meta: &SourceMeta,
        meta_error: Option<std::io::ErrorKind>,
        fs_path: &Path,
        abs_path: &Path,
        depth: usize,
        parent: (FileId, FsKind),
    ) -> Verdict {
        use Decision::{Fail, Read, Skip};
        if let Some(kind) = meta_error {
            return Verdict::Item(EntryType::File, Fail(io_reason(kind, None)));
        }
        let entry_type = match meta.kind {
            EntryKind::Dir => EntryType::Dir,
            EntryKind::Symlink => EntryType::Link,
            _ => EntryType::File,
        };
        // 0 路径太长：存不下，跳过。
        if path_units(abs_path) > self.limits().max_path_units {
            return Verdict::Item(entry_type, Skip(reason::PATH_TOO_LONG));
        }
        // 1 自身数据：按路径（目录标识在下面进入前比较）。
        if entry_type == EntryType::Dir && self.plan.protected.dir_path_hit(fs_path) {
            return Verdict::Item(entry_type, Skip(reason::OWN_DATA));
        }
        // 2 Windows 系统目录
        if cfg!(windows) && entry_type == EntryType::Dir && is_system_folder_name(name) {
            return Verdict::Item(entry_type, Skip(reason::SYSTEM_FOLDER));
        }
        // 3–6 链接、云占位、重解析点、特殊文件
        match meta.kind {
            EntryKind::Symlink => return Verdict::Item(entry_type, Skip(reason::SYMLINK)),
            EntryKind::CloudPlaceholder => {
                return Verdict::Item(entry_type, Skip(reason::CLOUD_PLACEHOLDER));
            }
            EntryKind::ReparsePoint => {
                return Verdict::Item(entry_type, Skip(reason::REPARSE_POINT));
            }
            EntryKind::Special => return Verdict::Item(entry_type, Skip(reason::SPECIAL_FILE)),
            EntryKind::File | EntryKind::Dir => {}
        }
        if entry_type != EntryType::Dir {
            // 9、11–14：文件
            return match self.file_filter_reason(name, name_text, rel, meta) {
                Some(code) => Verdict::Item(entry_type, Skip(code)),
                None => Verdict::Item(entry_type, Read),
            };
        }
        // 目录：1（标识）、7、8
        let id = match source::dir_identity(fs_path) {
            Ok(id) => id,
            Err(error) => {
                return Verdict::Item(
                    entry_type,
                    Fail(io_reason(error.kind(), error.raw_os_error())),
                );
            }
        };
        if self.plan.protected.dir_id_hit(id) {
            return Verdict::Item(entry_type, Skip(reason::OWN_DATA));
        }
        let fs_kind = if id.volume() == parent.0.volume() {
            parent.1
        } else {
            source::fs_kind(fs_path).unwrap_or(FsKind::Regular)
        };
        if let Some(code) = filesystem_gate(
            cfg!(unix),
            self.plan.filter.cross_mounts,
            self.root_volume,
            id.volume(),
            fs_kind,
        ) {
            return Verdict::Item(entry_type, Skip(code));
        }
        if is_ancestor_loop(self.stack.iter().map(|frame| &frame.id), &id) {
            return Verdict::Item(entry_type, Skip(reason::LOOP));
        }
        // 9 隐藏
        if meta.hidden && self.plan.filter.skip_hidden {
            return Verdict::Item(entry_type, Skip(reason::HIDDEN));
        }
        // 10 不递归、超深
        if !self.plan.filter.recursive {
            return Verdict::Item(entry_type, Skip(reason::NOT_RECURSIVE));
        }
        if depth + 1 > self.depth_limit {
            return Verdict::Item(entry_type, Skip(reason::TOO_DEEP));
        }
        // 11 exclude
        if self.plan.filter.excluded(name_text, rel) {
            return Verdict::Item(entry_type, Skip(reason::EXCLUDED));
        }
        Verdict::Enter { id, kind: fs_kind }
    }

    /// 进入一个目录：枚举成功就入栈，枚举失败按目录条目记（不致命）。
    #[allow(clippy::too_many_arguments)]
    fn enter(
        &mut self,
        root: usize,
        fs_path: &Path,
        abs_path: &Path,
        rel: String,
        depth: usize,
        (id, kind): (FileId, FsKind),
        name: &OsStr,
        meta: &SourceMeta,
    ) {
        let method = codes::method::FOLDER;
        match self.list_dir(fs_path) {
            Ok(Some(entries)) => {
                let inner = self.inner_names(root, fs_path);
                self.stack.push(Frame {
                    root,
                    fs: fs_path.to_path_buf(),
                    abs: abs_path.to_path_buf(),
                    rel,
                    depth,
                    id,
                    kind,
                    entries: entries.into_iter(),
                    inner,
                });
            }
            Ok(None) => self.push(
                root,
                EntryType::Dir,
                method,
                Decision::Skip(reason::DIR_TOO_LARGE),
                *meta,
                fs_path.to_path_buf(),
                abs_path.to_path_buf(),
                Some(rel),
                name,
            ),
            Err(error) => self.push(
                root,
                EntryType::Dir,
                method,
                Decision::Fail(io_reason(error.kind(), error.raw_os_error())),
                *meta,
                fs_path.to_path_buf(),
                abs_path.to_path_buf(),
                Some(rel),
                name,
            ),
        }
    }
}

/// 读不到元数据的条目用空元数据，其余用枚举到的。
fn meta_for_item(meta: &SourceMeta, meta_error: Option<std::io::ErrorKind>) -> SourceMeta {
    if meta_error.is_some() {
        unreadable_meta()
    } else {
        *meta
    }
}

impl Iterator for Walker<'_> {
    type Item = WalkItem;

    fn next(&mut self) -> Option<WalkItem> {
        loop {
            if let Some(item) = self.queue.pop_front() {
                return Some(item);
            }
            if self.stopped {
                return None;
            }
            if let Some(frame) = self.stack.last_mut() {
                match frame.entries.next() {
                    Some(entry) => self.step(entry),
                    None => {
                        self.stack.pop();
                    }
                }
            } else if self.next_root < self.plan.roots.len() {
                self.start_root();
            } else {
                return None;
            }
        }
    }
}
