//! 请求、遍历与单文件读取的测试共用的小工具：临时目录树、建链接、建计划、跑完遍历。
//!
//! 测试里的名字与内容都是虚构的。需要建符号链接、联接点、FIFO、隐藏与离线属性的用例，建不了时说明原因并跳过（不算失败）。
//! 这里是测试代码，可以直接用文件系统（xtask R11 只约束非测试代码）。

use std::fs;
use std::path::{Path, PathBuf};

use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::ImportParams;
use clairmap_platform::source;

use crate::modules::ingest::request::{ImportPlan, ImportSpec, ProtectedSet};
use crate::modules::ingest::walk::{Decision, EntryType, WalkItem, WalkSummary, Walker};

/// 测试被跳过时说明原因。
pub(super) fn skip(reason: &str) {
    eprintln!("跳过：{reason}");
}

/// 临时目录树：根是规范路径（Windows 为 `\\?\` 形式，所以保留名等都能直接建）。
pub(super) struct Tree {
    _dir: tempfile::TempDir,
    root: PathBuf,
    plain: PathBuf,
}

impl Tree {
    pub(super) fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("clairmap-ingest-")
            .tempdir()
            .expect("临时目录");
        let plain = dir.path().to_path_buf();
        let root = source::resolve_root(&plain).expect("解析临时目录").path;
        Self {
            _dir: dir,
            root,
            plain,
        }
    }

    /// 规范路径（Windows 为 `\\?\` 形式）：建文件、取标识都用它。
    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    /// 普通形式的路径（用户在命令行里会写的形式）。
    pub(super) fn plain(&self) -> &Path {
        &self.plain
    }

    /// 相对路径（`/` 分隔）对应的规范路径。
    pub(super) fn join(&self, rel: &str) -> PathBuf {
        let mut path = self.root.clone();
        for part in rel.split('/').filter(|part| !part.is_empty()) {
            path.push(part);
        }
        path
    }

    /// 写文件（自动建上级目录）。
    pub(super) fn write(&self, rel: &str, content: &[u8]) -> PathBuf {
        let path = self.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("建上级目录");
        }
        fs::write(&path, content).expect("写文件");
        path
    }

    /// 建目录。
    pub(super) fn mkdir(&self, rel: &str) -> PathBuf {
        let path = self.join(rel);
        fs::create_dir_all(&path).expect("建目录");
        path
    }
}

/// 建目录链接：Unix 用符号链接，Windows 用联接点（`mklink /J` 不需要管理员权限）。建不了返回 false。
#[cfg(unix)]
pub(super) fn make_dir_link(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
pub(super) fn make_dir_link(link: &Path, target: &Path) -> bool {
    std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(plain_path(link))
        .arg(plain_path(target))
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// `cmd` 不认 `\\?\` 前缀：去掉它。
#[cfg(windows)]
pub(super) fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text).to_string())
}

/// 建文件符号链接；Windows 没有权限（未开开发者模式）时返回 false。
#[cfg(unix)]
pub(super) fn make_file_link(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
pub(super) fn make_file_link(link: &Path, target: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

/// 给文件设隐藏属性（Windows 用 `attrib +h`；Unix 没有属性，调用方改用点文件）。返回是否成功。
#[cfg(windows)]
pub(super) fn set_hidden(path: &Path) -> bool {
    std::process::Command::new("attrib")
        .arg("+h")
        .arg(plain_path(path))
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub(super) fn set_hidden(_path: &Path) -> bool {
    false
}

/// 参数：给定的根（普通形式），其余缺省。
pub(super) fn params(paths: &[&Path]) -> ImportParams {
    ImportParams {
        paths: paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        ..ImportParams::default()
    }
}

/// 递归导入一个目录的参数。
pub(super) fn recursive(path: &Path) -> ImportParams {
    ImportParams {
        recursive: true,
        ..params(&[path])
    }
}

/// 缺省配置、没有受保护数据的计划。
pub(super) fn plan_for(params: &ImportParams) -> ImportPlan {
    plan_with(params, &ImportConfig::default(), ProtectedSet::empty())
}

/// 指定配置与受保护数据的计划。
pub(super) fn plan_with(
    params: &ImportParams,
    config: &ImportConfig,
    protected: ProtectedSet,
) -> ImportPlan {
    ImportSpec::parse(params, config)
        .expect("解析请求")
        .resolve(protected)
        .expect("解析根")
}

/// 跑完遍历，返回全部条目与汇总。
pub(super) fn walk_all(plan: &ImportPlan) -> (Vec<WalkItem>, WalkSummary) {
    let mut walker = Walker::new(plan);
    let items: Vec<WalkItem> = walker.by_ref().collect();
    (items, walker.summary())
}

/// 条目的相对路径（根本身是文件时取文件名）。
pub(super) fn rel_of(item: &WalkItem) -> String {
    item.shown
        .rel
        .clone()
        .unwrap_or_else(|| item.shown.name.clone())
}

/// （相对路径，种类，判定）的列表，便于整体断言。
pub(super) fn rows(items: &[WalkItem]) -> Vec<(String, EntryType, Decision)> {
    items
        .iter()
        .map(|item| (rel_of(item), item.entry, item.decision))
        .collect()
}

/// 按相对路径找条目。
pub(super) fn find<'a>(items: &'a [WalkItem], rel: &str) -> &'a WalkItem {
    items
        .iter()
        .find(|item| rel_of(item) == rel)
        .unwrap_or_else(|| panic!("遍历结果里没有 {rel}：{:?}", rows(items)))
}

/// 要读取的条目的相对路径。
pub(super) fn to_read(items: &[WalkItem]) -> Vec<String> {
    items
        .iter()
        .filter(|item| item.decision == Decision::Read)
        .map(rel_of)
        .collect()
}

/// 某个原因码的被跳过条目的相对路径。
pub(super) fn skipped_for(items: &[WalkItem], reason: &str) -> Vec<String> {
    items
        .iter()
        .filter(|item| item.decision == Decision::Skip(reason_static(reason)))
        .map(rel_of)
        .collect()
}

/// 把测试里写的原因码文本换成契约里的 `&'static str`（找不到就 panic，防止拼错）。
pub(super) fn reason_static(reason: &str) -> &'static str {
    clairmap_contracts::ingest::codes::reason::ALL
        .iter()
        .find(|code| **code == reason)
        .unwrap_or_else(|| panic!("未知的原因码 {reason}"))
}
