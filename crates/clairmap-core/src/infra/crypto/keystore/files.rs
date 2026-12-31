//! 密钥文件的读写辅助：限长读取、“先创建私有文件再写入”、不覆盖的原子发布、读取前的信封检查。
//!
//! - 写：目标文件一律以“新建、已存在则失败”的方式创建（`create_private_file`：Windows 创建时就带只授当前用户的 DACL，
//!   Unix 创建时就是 0600），所以不存在先以宽松权限落盘再收紧的窗口，也绝不覆盖已有文件（覆盖密钥文件会让现有数据永久无法解密）。
//!   `master.key`、`client.json`、`project.key` 都经 [`publish_new_private_file`]：先写同目录的私有临时文件并同步，
//!   再用硬链接把它发布为目标名，所以目标名一旦出现就是完整的，读者不会读到空文件或半成品，进程中途被杀也不会留下截断的密钥文件。
//!   密钥目录里的文件用严格版（[`Home::KeyDir`]：能限制访问的文件系统上只授当前用户并读回核对，不能限制访问时照常写入、
//!   把判定交给调用方提醒），数据目录里由主密钥包裹的文件尽力而为（[`Home::DataDir`]）。
//! - 信封检查：先只看 `format`、`version`、`suite`、`protection` 这几个不含秘密的字段，让“来自更新版本”“套件还没实现”“保护方式还没实现”
//!   得到明确的“不支持”错误，而不是笼统的“格式错误”；通过之后再做严格的类型化解析（拒绝多余字段）。
//! - 错误一律不转述 JSON 解析器的文本（它可能引用文件内容），只给出固定的原因（SEC-006、LOG-004）。

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use clairmap_platform::{AccessControl, create_private_file, create_private_file_best_effort};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use zeroize::Zeroizing;

use super::derive::hex_encode;
use super::error::KeyError;
// “硬链接不被支持”的判定与对象存储共用（`vault/publish.rs`），放在 `infra::fsutil`。
use crate::infra::fsutil::hard_link_unsupported;

/// 密钥相关文件的大小上限。实际文件只有几百字节到一两 KiB；超过上限几乎肯定是指错了文件，不读入内存。
pub(super) const MAX_KEY_FILE_BYTES: u64 = 64 * 1024;

/// 文件里出现本程序不认识的取值时，错误信息里写的占位文字（不回显文件里的任意文本）。
const UNRECOGNIZED: &str = "无法识别";

/// 崩溃残留的临时文件超过这个年龄才清理：正在发布的临时文件只存在几毫秒，一小时足够把“仍在运行”排除在外。
pub(super) const STALE_TEMP_AGE: Duration = Duration::from_secs(60 * 60);

/// 临时文件名里随机部分的字节数。名字是 `.` + 十六进制 + `.tmp`，尽量短：
/// 目标路径在系统长度限制内时，临时路径不应因为名字更长而超限。
const TEMP_NAME_RANDOM_BYTES: usize = 4;

/// 读取密钥相关文件，限长；内容放在会清零的缓冲里。文件不存在时返回 [`KeyError::NotFound`]。
pub(super) fn read_key_file(
    path: &Path,
    what: &'static str,
    hint: &str,
) -> Result<Zeroizing<Vec<u8>>, KeyError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(KeyError::not_found(path, what, hint));
        }
        Err(error) => return Err(KeyError::io(path, error)),
    };
    let mut bytes = Zeroizing::new(Vec::with_capacity(4096));
    file.take(MAX_KEY_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| KeyError::io(path, error))?;
    if bytes.len() as u64 > MAX_KEY_FILE_BYTES {
        return Err(KeyError::format(path, "文件大小异常，不像是密钥文件"));
    }
    Ok(bytes)
}

/// 以“新建、已存在则失败”的方式直接创建私有文件并写入。
///
/// 写入或同步失败时删除这个刚创建的半成品，避免留下截断的密钥文件。
// 暂无非测试调用方：目前只有测试直接新建私有文件。
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn create_new_private_file(
    path: &Path,
    bytes: &[u8],
    what: &'static str,
) -> Result<Placed, KeyError> {
    create_private_with(path, what, &write_and_sync(bytes), Access::Required)
}

/// 新建私有文件时，“只授当前用户”怎么保证。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    /// 严格版（`create_private_file`）：能限制访问的文件系统上只授当前用户，建好后读回核对，不符就删掉刚建的文件并报错；
    /// 不能限制访问（没有访问控制或无法确认）时照常写入，把判定交回来，由调用方提醒（ADR-0033 的补充，2026-12-02）。
    Required,
    /// 尽力而为（`create_private_file_best_effort`）：任何文件系统上都不读回、不判定。Linux 上 vfat、exfat 对属主（含 root）的
    /// chmod 返回成功而不生效，非属主才得到 `EPERM`，所以要据此警告的调用方自己读回：`key export` 写到 U 盘时
    /// （ADR-0033 第 5 节第 2 条）。
    BestEffort,
}

/// 新建的文件所在文件系统的判定：严格版（[`Access::Required`]）由平台层交回，尽力版不判定，为 `None`。
pub(super) type Placed = Option<AccessControl>;

/// 密钥相关文件放在哪个目录：决定 [`Access`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Home {
    /// 密钥目录里的 `master.key` 与 `key-import.pending`：严格版，判定交给调用方（新建或导入主密钥时据此提醒）。
    KeyDir,
    /// 数据目录里的 `client.json` 与 `project.key`：内容由主密钥包裹，尽力而为。数据目录放在不能限制访问的位置上
    /// 照常使用，由 `doctor` 提醒（ADR-0033 的补充，2026-12-02）。
    DataDir,
}

impl Home {
    pub(super) fn access(self) -> Access {
        match self {
            Self::KeyDir => Access::Required,
            Self::DataDir => Access::BestEffort,
        }
    }
}

/// 把 `bytes` 写进文件并同步到磁盘。
pub(super) fn write_and_sync(bytes: &[u8]) -> impl Fn(&mut File) -> io::Result<()> {
    move |file| file.write_all(bytes).and_then(|()| file.sync_all())
}

/// [`create_new_private_file`] 的核心：文件内容由 `fill` 写入。`fill` 失败时删除半成品（测试借此注入写入故障）。
/// 返回新文件所在文件系统的判定（[`Placed`]）。
fn create_private_with(
    path: &Path,
    what: &'static str,
    fill: &dyn Fn(&mut File) -> io::Result<()>,
    access: Access,
) -> Result<Placed, KeyError> {
    let created = match access {
        Access::Required => {
            create_private_file(path).map(|created| (created.file, Some(created.access)))
        }
        Access::BestEffort => create_private_file_best_effort(path).map(|file| (file, None)),
    };
    let (mut file, placed) = match created {
        Ok(created) => created,
        Err(error) if error.is_already_exists() => {
            return Err(KeyError::already_exists(path, what));
        }
        Err(error) => return Err(KeyError::from_platform(path, error)),
    };
    let written = fill(&mut file);
    drop(file);
    if let Err(error) = written {
        // 半成品里没有完整的密钥；删除失败也无妨，下次创建会因“已存在”而明确报错。
        let _ = fs::remove_file(path);
        return Err(KeyError::io(path, error));
    }
    Ok(placed)
}

/// 原子发布一个新的私有文件（`master.key`、`client.json`、`project.key`）：
/// 先写同目录的私有临时文件并同步，再用硬链接把它发布为目标名，最后删除临时名。
///
/// 硬链接在目标已存在时失败，所以与并发的另一个进程竞争时也不会覆盖已有文件；读者要么看不到目标，要么看到完整内容。
/// 只有“文件系统不支持硬链接”（FAT32、exFAT、部分网络与 FUSE 文件系统）时才退回到直接新建目标文件（同样不覆盖，只是不再原子）；
/// 其他失败（权限、磁盘、共享冲突……）原样返回，不悄悄降级成非原子的写法。
/// 发布之前先清掉崩溃遗留的、超过一小时的临时文件（内容与目标一样受保护，但不清理会慢慢累积）。
/// `home` 决定“只授当前用户”怎么保证（[`Home::access`]），临时文件与退回直接新建的目标文件都按它创建。
/// 返回发布出来的文件所在文件系统的判定（[`Placed`]：严格版才有）。
pub(super) fn publish_new_private_file(
    path: &Path,
    bytes: &[u8],
    what: &'static str,
    home: Home,
) -> Result<Placed, KeyError> {
    publish_with(
        path,
        what,
        &write_and_sync(bytes),
        &|from, to| fs::hard_link(from, to),
        home.access(),
    )
}

/// [`publish_new_private_file`] 的核心：内容由 `fill` 写入，硬链接由 `link` 完成（测试借此注入写入故障与硬链接故障）。
fn publish_with(
    path: &Path,
    what: &'static str,
    fill: &dyn Fn(&mut File) -> io::Result<()>,
    link: &dyn Fn(&Path, &Path) -> io::Result<()>,
    access: Access,
) -> Result<Placed, KeyError> {
    if let Some(dir) = path.parent() {
        remove_stale_temp_files(dir, STALE_TEMP_AGE);
    }
    let (temp, staged) = create_temp_beside(path, what, fill, access)?;
    publish_staged(&temp, staged, path, what, fill, link, access)
}

/// 把已经写好并同步的私有临时文件 `temp` 发布为 `path`：硬链接（目标已存在则失败，绝不覆盖），然后删除临时名。
/// 只有文件系统不支持硬链接时才退回到直接新建目标文件（`fill` 再写一遍，同样不覆盖，按 `access` 创建）。`key export` 在发布之前先提交审计事件，
/// 所以把“写临时文件”与“发布”分成两步（见 `transfer.rs`）。
///
/// `staged` 是临时文件的判定；返回目标文件的判定：硬链接发布的就是临时文件本身，退回直接新建时是新文件的。
pub(super) fn publish_staged(
    temp: &Path,
    staged: Placed,
    path: &Path,
    what: &'static str,
    fill: &dyn Fn(&mut File) -> io::Result<()>,
    link: &dyn Fn(&Path, &Path) -> io::Result<()>,
    access: Access,
) -> Result<Placed, KeyError> {
    // 临时名只是同一份内容的另一个名字（无论成败都不再需要）；删除失败不影响结果，密钥目录里的残留由之后的发布清理。
    publish_staged_reporting(temp, staged, path, what, fill, link, access).0
}

/// 同 [`publish_staged`]，另外交出临时名的删除结果：`Some(错误)` 表示临时文件没能删掉、还留在原处；
/// `access` 用于卷不支持硬链接、退回直接新建目标文件的那一步。
///
/// `key export` 用它：导出目录不在任何“清理残留临时文件”的范围里，残留的临时文件就是一份明文主密钥，必须告诉用户它在哪里。
pub(super) fn publish_staged_reporting(
    temp: &Path,
    staged: Placed,
    path: &Path,
    what: &'static str,
    fill: &dyn Fn(&mut File) -> io::Result<()>,
    link: &dyn Fn(&Path, &Path) -> io::Result<()>,
    access: Access,
) -> (Result<Placed, KeyError>, Option<io::Error>) {
    let outcome = link(temp, path);
    let removal = remove_temp(temp).err();
    (
        finish_publish(outcome, staged, path, what, fill, access),
        removal,
    )
}

/// 删除发布用的临时名。测试可以让下一次删除“失败”（文件留在原处），模拟被杀毒软件或索引服务占用。
fn remove_temp(temp: &Path) -> io::Result<()> {
    #[cfg(test)]
    if test_hooks::take_temp_removal_failure() {
        return Err(io::Error::other("测试注入的删除失败"));
    }
    match fs::remove_file(temp) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// 硬链接的结果转成发布的结果（见 [`publish_staged`]）。
fn finish_publish(
    outcome: io::Result<()>,
    staged: Placed,
    path: &Path,
    what: &'static str,
    fill: &dyn Fn(&mut File) -> io::Result<()>,
    access: Access,
) -> Result<Placed, KeyError> {
    match outcome {
        Ok(()) => {
            sync_parent_dir(path);
            Ok(staged)
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            Err(KeyError::already_exists(path, what))
        }
        Err(error) if hard_link_unsupported(&error) => {
            let placed = create_private_with(path, what, fill, access)?;
            sync_parent_dir(path);
            Ok(placed)
        }
        Err(error) => Err(KeyError::io(path, error)),
    }
}

/// 在目标旁边新建临时文件并写入内容，返回临时文件的路径与判定。随机名撞上已有文件（概率约 2^-32）就换一个名字再试。
pub(super) fn create_temp_beside(
    path: &Path,
    what: &'static str,
    fill: &dyn Fn(&mut File) -> io::Result<()>,
    access: Access,
) -> Result<(PathBuf, Placed), KeyError> {
    let mut last = None;
    for _ in 0..4 {
        let temp = temp_name_beside(path)?;
        match create_private_with(&temp, what, fill, access) {
            Ok(placed) => return Ok((temp, placed)),
            Err(error @ KeyError::AlreadyExists { .. }) => last = Some(error),
            Err(error) => return Err(error),
        }
    }
    Err(last.unwrap_or(KeyError::Random))
}

/// 目标文件旁边的临时文件名：`.<8 位随机十六进制>.tmp`。
fn temp_name_beside(path: &Path) -> Result<PathBuf, KeyError> {
    let mut random = [0u8; TEMP_NAME_RANDOM_BYTES];
    getrandom::fill(&mut random).map_err(|_| KeyError::Random)?;
    Ok(path.with_file_name(format!(".{}.tmp", hex_encode(&random))))
}

/// 是否是 [`publish_new_private_file`] 产生的临时文件名（`.xxxxxxxx.tmp`）。
pub(super) fn is_temp_file_name(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|name| name.strip_prefix('.')?.strip_suffix(".tmp"))
        .is_some_and(|digits| {
            digits.len() == TEMP_NAME_RANDOM_BYTES * 2
                && digits
                    .bytes()
                    .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
        })
}

/// 删除目录里年龄不小于 `older_than` 的临时文件（崩溃遗留）。尽力而为：读不了目录、删不掉都当作没有。
pub(super) fn remove_stale_temp_files(dir: &Path, older_than: Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !is_temp_file_name(&entry.file_name()) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let stale = metadata.is_file()
            && metadata
                .modified()
                .ok()
                .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                .is_some_and(|age| age >= older_than);
        if stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// 发布之后把目录项同步到磁盘（Unix）：否则断电可能丢失刚发布的名字而文件数据已落盘。Windows 不支持同步目录。
pub(crate) fn sync_parent_dir(path: &Path) {
    #[cfg(unix)]
    if let Some(parent) = path.parent()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// 信封里不含秘密的几个字段。字段取 `Value` 是为了区分“缺失”“类型不符”“取值不认识”。
#[derive(Deserialize)]
struct Envelope {
    format: Option<Value>,
    version: Option<Value>,
    suite: Option<Value>,
    protection: Option<Value>,
}

/// 解析密钥相关的 JSON 文件：先做信封检查，再做严格的类型化解析。
///
/// - `format` 必须等于 `expected_format`，`version` 必须是 1；
/// - 若有 `suite`，只接受 `std-v1`（`gm-v1` 是预留的，现在返回“不支持”）；
/// - 若有 `protection`，只接受 `none`（`dpapi`、`passphrase`、`tpm` 是预留的，现在返回“不支持”）。
pub(super) fn parse_key_json<T: DeserializeOwned>(
    path: &Path,
    bytes: &[u8],
    expected_format: &str,
) -> Result<T, KeyError> {
    let envelope: Envelope = serde_json::from_slice(bytes)
        .map_err(|_| KeyError::format(path, "不是合法的 JSON 对象"))?;

    match &envelope.format {
        Some(Value::String(format)) if format == expected_format => {}
        Some(_) => {
            return Err(KeyError::format(
                path,
                "format 字段不符，这不是预期类型的文件",
            ));
        }
        None => return Err(KeyError::format(path, "缺少 format 字段")),
    }

    match &envelope.version {
        Some(Value::Number(number)) => match number.as_u64() {
            Some(1) => {}
            Some(other) => return Err(KeyError::unsupported(path, "文件版本", other.to_string())),
            None => return Err(KeyError::format(path, "version 字段不是非负整数")),
        },
        Some(_) => return Err(KeyError::format(path, "version 字段类型不符")),
        None => return Err(KeyError::format(path, "缺少 version 字段")),
    }

    match &envelope.suite {
        None => {}
        Some(Value::String(suite)) => match suite.as_str() {
            "std-v1" => {}
            "gm-v1" => return Err(KeyError::unsupported(path, "算法套件", "gm-v1")),
            _ => return Err(KeyError::unsupported(path, "算法套件", UNRECOGNIZED)),
        },
        Some(_) => return Err(KeyError::format(path, "suite 字段类型不符")),
    }

    match &envelope.protection {
        None => {}
        Some(Value::String(protection)) => match protection.as_str() {
            "none" => {}
            name @ ("dpapi" | "passphrase" | "tpm") => {
                return Err(KeyError::unsupported(path, "保护方式", name));
            }
            _ => return Err(KeyError::unsupported(path, "保护方式", UNRECOGNIZED)),
        },
        Some(_) => return Err(KeyError::format(path, "protection 字段类型不符")),
    }

    serde_json::from_slice(bytes).map_err(|_| KeyError::format(path, "字段缺失、多余或取值不合法"))
}

/// 测试挂钩：让当前线程下一次删除发布用的临时名失败（文件留在原处）。
#[cfg(test)]
pub(crate) mod test_hooks {
    use std::cell::Cell;

    thread_local! {
        static FAIL_TEMP_REMOVAL: Cell<bool> = const { Cell::new(false) };
    }

    /// 下一次删除临时名时“失败”，文件留在原处。
    pub(crate) fn fail_next_temp_removal() {
        FAIL_TEMP_REMOVAL.with(|flag| flag.set(true));
    }

    pub(super) fn take_temp_removal_failure() -> bool {
        FAIL_TEMP_REMOVAL.with(Cell::take)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// 每个测试一个独立的临时目录。
    fn scratch() -> tempfile::TempDir {
        tempfile::tempdir().expect("创建临时目录")
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("列目录")
            .map(|entry| {
                entry
                    .expect("目录项")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_temp_names_are_short_and_recognized() {
        let target = Path::new("keys").join("client.json");
        let name = temp_name_beside(&target).expect("临时名");
        assert_eq!(name.parent(), target.parent());
        let file = name.file_name().expect("文件名");
        assert!(is_temp_file_name(file), "{file:?}");
        assert_eq!(file.len(), 1 + TEMP_NAME_RANDOM_BYTES * 2 + 4, "{file:?}");
        for not_temp in [
            "client.json",
            ".client.json.0123456789abcdef.tmp",
            ".0123456.tmp",
            ".0123456g.tmp",
            ".0123456A.tmp",
            "0123456789.tmp",
            ".012345678.tmp",
            ".01234567.bak",
        ] {
            assert!(!is_temp_file_name(OsStr::new(not_temp)), "{not_temp}");
        }
        assert!(is_temp_file_name(OsStr::new(".0123abcd.tmp")));
    }

    /// 密钥目录里的文件用严格版，交回所在文件系统的判定；数据目录里由主密钥包裹的文件尽力而为，不判定。两种都照常发布、不覆盖。
    // REQ: SEC-002
    #[test]
    fn sec_002_key_dir_files_are_strict_and_data_dir_files_best_effort() {
        assert_eq!(Home::KeyDir.access(), Access::Required);
        assert_eq!(Home::DataDir.access(), Access::BestEffort);
        let dir = scratch();
        let volume = clairmap_platform::access_control(dir.path()).expect("临时目录的判定");
        for (name, home, expected) in [
            ("master.key", Home::KeyDir, Some(volume)),
            ("client.json", Home::DataDir, None),
        ] {
            let target = dir.path().join(name);
            let placed =
                publish_new_private_file(&target, b"payload", "测试文件", home).expect("发布");
            assert_eq!(placed, expected, "{name}");
            assert_eq!(fs::read(&target).expect("读回"), b"payload");
            let again = publish_new_private_file(&target, b"other", "测试文件", home);
            assert!(
                matches!(again, Err(KeyError::AlreadyExists { .. })),
                "{again:?}"
            );
        }
        assert_eq!(names(dir.path()), ["client.json", "master.key"]);
    }

    /// 文件系统不能限制访问时（ADR-0033 的补充，2026-12-02），密钥目录里的文件照常发布并交回判定，由调用方提醒；
    /// 不支持硬链接、退回直接新建时也一样；都不覆盖已有文件，也不留临时文件。
    // REQ: SEC-002
    #[test]
    fn sec_002_key_dir_files_on_volumes_without_access_control_are_published_and_report_it() {
        let dir = scratch();
        let control = AccessControl::Unverifiable("nfs");
        let _forced = clairmap_platform::volume::test_hooks::force(control);
        let target = dir.path().join("master.key");
        let placed = publish_new_private_file(&target, b"payload", "测试文件", Home::KeyDir)
            .expect("照常发布");
        assert_eq!(placed, Some(control));
        assert_eq!(fs::read(&target).expect("读回"), b"payload");
        let again = publish_new_private_file(&target, b"other", "测试文件", Home::KeyDir);
        assert!(
            matches!(again, Err(KeyError::AlreadyExists { .. })),
            "{again:?}"
        );

        let fallback = dir.path().join("key-import.pending");
        let unsupported = |_: &Path, _: &Path| Err(io::Error::from(io::ErrorKind::Unsupported));
        let placed = publish_with(
            &fallback,
            "测试文件",
            &write_and_sync(b"marker"),
            &unsupported,
            Access::Required,
        )
        .expect("不支持硬链接时直接创建");
        assert_eq!(placed, Some(control));
        assert_eq!(fs::read(&fallback).expect("读回"), b"marker");
        assert_eq!(names(dir.path()), ["key-import.pending", "master.key"]);
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_only_unsupported_hard_link_errors_may_fall_back_to_a_direct_create() {
        for kind in [io::ErrorKind::Unsupported, io::ErrorKind::CrossesDevices] {
            assert!(hard_link_unsupported(&io::Error::from(kind)), "{kind:?}");
        }
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::NotFound,
            io::ErrorKind::Interrupted,
            io::ErrorKind::WouldBlock,
            io::ErrorKind::StorageFull,
            io::ErrorKind::AlreadyExists,
            io::ErrorKind::Other,
        ] {
            assert!(!hard_link_unsupported(&io::Error::from(kind)), "{kind:?}");
        }
        // 平台上“文件系统不支持硬链接”的真实错误码。
        #[cfg(windows)]
        {
            assert!(hard_link_unsupported(&io::Error::from_raw_os_error(1)));
            assert!(hard_link_unsupported(&io::Error::from_raw_os_error(50)));
            // ERROR_ACCESS_DENIED、ERROR_SHARING_VIOLATION、ERROR_DISK_FULL、ERROR_PATH_NOT_FOUND 都不是“不支持”。
            for code in [5, 32, 112, 3] {
                assert!(
                    !hard_link_unsupported(&io::Error::from_raw_os_error(code)),
                    "{code}"
                );
            }
        }
        #[cfg(unix)]
        {
            assert!(hard_link_unsupported(&io::Error::from_raw_os_error(1)));
            // EACCES、ENOENT、ENOSPC 都不是“不支持”。
            for code in [13, 2, 28] {
                assert!(
                    !hard_link_unsupported(&io::Error::from_raw_os_error(code)),
                    "{code}"
                );
            }
        }
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_publish_falls_back_to_a_direct_create_only_when_hard_links_are_unsupported() {
        let dir = scratch();
        let target = dir.path().join("client.json");
        let attempts = Cell::new(0);
        let unsupported = |_: &Path, _: &Path| {
            attempts.set(attempts.get() + 1);
            Err(io::Error::from(io::ErrorKind::Unsupported))
        };
        publish_with(
            &target,
            "测试文件",
            &write_and_sync(b"payload"),
            &unsupported,
            Access::Required,
        )
        .expect("不支持硬链接时直接创建");
        assert_eq!(attempts.get(), 1);
        assert_eq!(fs::read(&target).expect("读回"), b"payload");
        assert_eq!(names(dir.path()), ["client.json"], "不留临时文件");

        // 回退同样不覆盖：目标已存在时报“已存在”，文件原样。
        let again = publish_with(
            &target,
            "测试文件",
            &write_and_sync(b"other"),
            &unsupported,
            Access::Required,
        );
        assert!(
            matches!(again, Err(KeyError::AlreadyExists { .. })),
            "{again:?}"
        );
        assert_eq!(fs::read(&target).expect("读回"), b"payload");
        assert_eq!(names(dir.path()), ["client.json"]);
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_other_hard_link_errors_are_returned_and_never_degrade_to_a_non_atomic_write() {
        let dir = scratch();
        let target = dir.path().join("project.key");
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::NotFound,
            io::ErrorKind::Interrupted,
            io::ErrorKind::StorageFull,
        ] {
            let fail = |_: &Path, _: &Path| Err(io::Error::from(kind));
            let error = publish_with(
                &target,
                "测试文件",
                &write_and_sync(b"payload"),
                &fail,
                Access::Required,
            )
            .expect_err("其他错误必须原样返回");
            match &error {
                KeyError::Io { path, source } => {
                    assert_eq!(path, &target);
                    assert_eq!(source.kind(), kind, "保留原始错误");
                }
                other => panic!("预期读写错误，实际是 {other:?}"),
            }
            assert!(!target.exists(), "{kind:?}：不得悄悄直接创建目标");
            assert!(names(dir.path()).is_empty(), "{kind:?}：不留临时文件");
        }
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_a_failed_write_leaves_neither_the_target_nor_a_partial_file() {
        let dir = scratch();
        let path = dir.path().join("master.key");
        let broken = |file: &mut File| {
            file.write_all(b"half of the secret")?;
            Err(io::Error::other("磁盘满"))
        };
        let error = create_private_with(&path, "测试文件", &broken, Access::Required)
            .expect_err("写入失败");
        assert!(matches!(error, KeyError::Io { .. }), "{error:?}");
        assert!(!path.exists(), "半成品必须删除");
        assert!(names(dir.path()).is_empty());
        // 失败后可以重新创建（没有被“已存在”挡住）。
        create_new_private_file(&path, b"whole", "测试文件").expect("重新创建");
        assert_eq!(fs::read(&path).expect("读回"), b"whole");

        // 发布路径上的写入失败同样不留临时文件、也不出现目标，硬链接根本不会被尝试。
        let target = dir.path().join("client.json");
        let linked = Cell::new(false);
        let link = |_: &Path, _: &Path| {
            linked.set(true);
            Ok(())
        };
        let error = publish_with(&target, "测试文件", &broken, &link, Access::Required)
            .expect_err("写入失败");
        assert!(matches!(error, KeyError::Io { .. }), "{error:?}");
        assert!(!linked.get() && !target.exists());
        assert_eq!(names(dir.path()), ["master.key"], "临时文件已清理");
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_crash_leftovers_are_swept_when_old_and_never_touch_fresh_or_foreign_files() {
        let dir = scratch();
        let stale = dir.path().join(".0000aaaa.tmp");
        let fresh = dir.path().join(".1111bbbb.tmp");
        let foreign = dir.path().join(".notes.tmp");
        let keep = dir.path().join("master.key");
        for path in [&stale, &fresh, &foreign, &keep] {
            fs::write(path, b"x").expect("写文件");
        }
        let two_hours_ago = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
        fs::OpenOptions::new()
            .write(true)
            .open(&stale)
            .and_then(|file| file.set_modified(two_hours_ago))
            .expect("改时间");

        remove_stale_temp_files(dir.path(), STALE_TEMP_AGE);
        assert!(!stale.exists(), "超过一小时的残留应清理");
        assert!(fresh.exists(), "新近的临时文件可能属于正在运行的进程");
        assert!(
            foreign.exists() && keep.exists(),
            "不是本程序命名的文件不碰"
        );

        // 发布之前会顺手清理；清理不影响发布本身。
        fs::OpenOptions::new()
            .write(true)
            .open(&fresh)
            .and_then(|file| file.set_modified(two_hours_ago))
            .expect("改时间");
        let target = dir.path().join("client.json");
        publish_new_private_file(&target, b"payload", "测试文件", Home::DataDir).expect("发布");
        assert!(!fresh.exists(), "发布时清理了过期残留");
        assert_eq!(fs::read(&target).expect("读回"), b"payload");
        assert!(foreign.exists() && keep.exists());
        // 不存在的目录不会让清理出错。
        remove_stale_temp_files(&dir.path().join("missing"), Duration::ZERO);
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_concurrent_publishers_never_overwrite_and_exactly_one_wins() {
        let dir = scratch();
        let target = dir.path().join("client.json");
        let workers = 8;
        let barrier = std::sync::Barrier::new(workers);
        let outcomes: Vec<Result<Placed, KeyError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|index| {
                    let (target, barrier) = (&target, &barrier);
                    scope.spawn(move || {
                        barrier.wait();
                        let payload = format!("writer-{index}");
                        publish_new_private_file(
                            target,
                            payload.as_bytes(),
                            "测试文件",
                            Home::KeyDir,
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("线程正常结束"))
                .collect()
        });
        let winners = outcomes.iter().filter(|outcome| outcome.is_ok()).count();
        assert_eq!(winners, 1, "{outcomes:?}");
        for outcome in &outcomes {
            if let Err(error) = outcome {
                assert!(matches!(error, KeyError::AlreadyExists { .. }), "{error:?}");
            }
        }
        let content = fs::read_to_string(&target).expect("读回");
        assert!(content.starts_with("writer-"), "{content}");
        assert_eq!(names(dir.path()), ["client.json"], "输家的临时文件都已清理");
    }
}
