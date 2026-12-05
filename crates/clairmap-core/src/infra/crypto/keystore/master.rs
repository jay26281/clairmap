//! 主密钥 MK 与 `master.key`（SEC-001、SEC-002、PLT-005；crypto.md 第 4 节，ADR-0026）。
//!
//! - 创建：`ensure_private_dir` 新建密钥目录，或检查已有的密钥目录、只在有收紧能解决的问题时收紧（已经正确的目录不改写，
//!   并发创建时晚到的一方不会去改先到者正在发布的文件），再用“私有临时文件 + 硬链接”原子发布 `master.key`
//!   （临时文件创建时就只授当前用户、写完并同步后才以目标名出现、已存在则失败、绝不覆盖）。
//!   密钥目录在不能限制访问的位置上（FAT32、exFAT、NFS、SMB 等，平台层判为没有访问控制或无法确认）时照常创建，
//!   并把判定（`AccessControl`）交给调用方，由它提醒用户（ADR-0033 的补充，2026-12-02）。
//! - 读取：先按 ADR-0026 检查密钥目录及其中文件的权限，再逐项校验文件内容。
//! - 修复：已有 `master.key` 的密钥目录权限出了 `Error` 级问题（常见于把备份的 `master.key` 移进来）时，
//!   [`repair_key_dir_permissions`] 只收紧、绝不放宽，由 `clairmap init` 调用。
//!
//! # 权限检查结果的处理（ADR-0026）
//!
//! `check_private_dir` 的发现分两级：`Error` 表示保护目标没有达成（他人可访问、符号链接、属主不对……），
//! 读取直接拒绝并给出修复建议；`Warning` 表示需要人工判断（所有者不是当前用户、权限位不是恰好 0600、嵌套过深……），
//! 读取照常进行，由 `doctor` 展示（PLT-011）；需要在读取时一并拿到警告的调用方用 [`load_master_key_with_warnings`]。
//! 密钥目录在不能限制访问的位置上时，平台层不检查权限（那里的权限说明不了谁能访问），读取照常进行，提醒只在新建与导入时、
//! 以及 `doctor` 里给出，读取时不重复。
//! 此外 `master.key` 本身若是符号链接一律拒绝：Unix 上平台层已判为 `Error`，Windows 上平台层只警告且不检查链接目标，
//! 这里补上，使两个平台一致。
//!
//! # 数据目录与密钥目录重合
//!
//! PLT-007 把“二者重合或互相包含”定为警告而不是拒绝。重合时数据目录里的条目（锁文件、数据库……）也在密钥目录里：
//! 创建时它们不算“无关文件”，读取与检查时它们不按密钥的要求检查（它们由别的组件创建，不是密钥）。
//! 哪些条目属于数据目录由调用方（运行时）决定，经 `tolerate` / `skip` 回调传入；不传就是严格模式。

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::keystore::{
    CipherSuite, KEY_FILE_FORMAT, KEY_FILE_VERSION, KeyFile, Protection,
};
use clairmap_platform::{
    AccessControl, Finding, PlatformError, all_errors_repairable, check_private_dir_skipping, code,
    ensure_private_dir, has_error,
};
use serde::Deserialize;
use serde::de::{self, Deserializer, Visitor};
use zeroize::{Zeroize, Zeroizing};

use super::derive::{
    KEY_LEN, Secret32, derive_subkey, is_key_id, key_id_of, label, random_secret,
    secret32_from_slice,
};
use super::error::KeyError;
use super::files::{
    Home, is_temp_file_name, parse_key_json, publish_new_private_file, read_key_file,
};
use super::time::now_rfc3339_millis;
use super::transfer::KEY_IMPORT_PENDING_FILE;

/// 密钥目录中主密钥文件的文件名。
pub(crate) const MASTER_KEY_FILE: &str = "master.key";

const MASTER_KEY_WHAT: &str = "主密钥文件";

/// 解码缓冲的大小，以及可以拿去解码的 base64 文本长度上限（解码后不超过缓冲）。
/// 标准字母表、带填充的 base64 里 32 字节恰好是 44 个字符，超过上限的文本一定不是 32 字节的合法编码。
const DECODE_BUFFER_LEN: usize = 96;
const DECODE_INPUT_LIMIT: usize = DECODE_BUFFER_LEN / 3 * 4;

/// 主密钥 MK：256 位随机数。释放时清零；不实现 `Clone`，`Debug` 只输出公开的密钥 ID。
pub(crate) struct MasterKey {
    key: Secret32,
    key_id: String,
}

impl MasterKey {
    fn new(key: Secret32) -> Self {
        let key_id = key_id_of(&key);
        Self { key, key_id }
    }

    /// 密钥 ID：SHA-256(MK) 的前 16 位十六进制（公开标识，不是秘密）。
    pub(crate) fn key_id(&self) -> &str {
        &self.key_id
    }

    /// 是否是同一把主密钥：先比公开的 `key_id`，相同才逐字节比较密钥本身（`key_id` 只是 64 位前缀，不能单独作证）。
    pub(crate) fn same_key(&self, other: &MasterKey) -> bool {
        self.key_id == other.key_id && *self.key == *other.key
    }

    /// 全局库密钥 = HKDF(MK, "clairmap/v1/global-db")。
    pub(crate) fn global_db_key(&self) -> Secret32 {
        derive_subkey(&self.key, label::GLOBAL_DB)
    }

    /// 原始密钥字节，只给本模块族内部用来包裹与派生。
    pub(super) fn secret(&self) -> &[u8; KEY_LEN] {
        &self.key
    }
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MasterKey")
            .field("key_id", &self.key_id)
            .finish_non_exhaustive()
    }
}

/// 创建主密钥：生成 256 位随机数，写入 `key_dir/master.key`，返回内存中的主密钥。
///
/// - `key_dir` 不存在则创建（缺失的上级目录按默认权限创建），已存在则检查，有收紧能解决的问题时收紧为仅当前用户可访问
///   （已经正确的不改写，见 `ensure_private_dir`）；收紧会改动目录内全部已有文件的权限，所以已存在且非空
///   （且其中没有 `master.key`）的目录拒绝，返回 [`KeyError::DirNotEmpty`]，避免把 `--key-dir` 误指到文档目录时批量改权限。
/// - `master.key` 已存在时返回 [`KeyError::AlreadyExists`]，文件原样保留。
/// - 并发安全：两个进程（或线程）同时创建同一个密钥目录里的 `master.key` 时，恰有一个成功，另一个得到 `AlreadyExists`。
// 暂无非测试调用方：运行时经带提示的版本创建，目前只有测试直接调用。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn create_master_key(key_dir: &Path) -> Result<MasterKey, KeyError> {
    create_master_key_tolerating(key_dir, &|_| false).map(|(master, _)| master)
}

/// 同 [`create_master_key`]，但目录里 `tolerate` 返回 `true` 的条目不算“无关文件”，并交回密钥目录所在位置的判定：
/// 不是 `Enforced` 时主密钥照常写成，调用方据此提醒用户（ADR-0033 的补充，2026-12-02）。
///
/// 给“数据目录与密钥目录重合或互相包含”用：数据目录里程序自己建的条目（生命周期锁等）不会让密钥目录被判为非空。
/// 本模块自己的临时文件（`.xxxxxxxx.tmp`，并发创建时对方可能刚写到一半）总是被容忍。
pub(crate) fn create_master_key_tolerating(
    key_dir: &Path,
    tolerate: &dyn Fn(&Path) -> bool,
) -> Result<(MasterKey, AccessControl), KeyError> {
    let path = key_dir.join(MASTER_KEY_FILE);
    // 有导入的待补记标记而没有 master.key：上次 `key import` 在发布主密钥之前中断了。新建一把主密钥会让那次导入永远对不上，
    // 所以不建，提示重新导入（SEC-014）。
    if fs::symlink_metadata(&path).is_err()
        && fs::symlink_metadata(key_dir.join(KEY_IMPORT_PENDING_FILE)).is_ok()
    {
        return Err(KeyError::ImportPending {
            path: key_dir.join(KEY_IMPORT_PENDING_FILE),
        });
    }
    let dir = prepare_new_key_dir(key_dir, tolerate)?;

    let master = MasterKey::new(random_secret()?);
    let bytes = key_file_bytes(&master, &path)?;
    let file = publish_new_private_file(&path, &bytes, MASTER_KEY_WHAT, Home::KeyDir)?;
    Ok((master, weaker(dir, file)))
}

/// 密钥目录与其中新文件两处判定里较弱的一处：任一处不能限制访问，就按不能限制交出（提醒宁多勿少）。
/// 新文件一般就落在密钥目录所在的文件系统上，两处相同；不同只可能是目录在两步之间被换掉。
pub(super) fn weaker(dir: AccessControl, file: Option<AccessControl>) -> AccessControl {
    match file {
        Some(file) if dir.is_enforced() && !file.is_enforced() => file,
        _ => dir,
    }
}

/// 准备放新 `master.key` 的密钥目录（创建与导入共用）：`master.key` 已存在返回“已存在”；目录已存在时，除了本模块的临时文件、
/// `tolerate` 返回 `true` 的条目之外不得有别的条目（[`KeyError::DirNotEmpty`]）；然后建立或收紧目录（见 `ensure_key_dir`）。
/// 返回密钥目录所在位置的判定。
pub(super) fn prepare_new_key_dir(
    key_dir: &Path,
    tolerate: &dyn Fn(&Path) -> bool,
) -> Result<AccessControl, KeyError> {
    let path = key_dir.join(MASTER_KEY_FILE);
    if fs::symlink_metadata(key_dir).is_ok_and(|metadata| metadata.is_dir()) {
        if fs::symlink_metadata(&path).is_ok() {
            return Err(KeyError::already_exists(&path, MASTER_KEY_WHAT));
        }
        let entries = fs::read_dir(key_dir).map_err(|error| KeyError::io(key_dir, error))?;
        for entry in entries {
            let entry = entry.map_err(|error| KeyError::io(key_dir, error))?;
            // 上面检查之后、列目录之前，并发的另一方刚好发布了 master.key：这是“已存在”，不是“有无关文件”。
            if entry.file_name() == MASTER_KEY_FILE {
                return Err(KeyError::already_exists(&path, MASTER_KEY_WHAT));
            }
            if is_temp_file_name(&entry.file_name()) || tolerate(&entry.path()) {
                continue;
            }
            return Err(KeyError::DirNotEmpty {
                path: key_dir.to_path_buf(),
            });
        }
    }
    ensure_key_dir(key_dir, &path)
}

/// 主密钥文件的完整内容（`clairmap-key-file`，`protection = none`，`created_at` 取当前时间）：`master.key` 与 `key export`
/// 的导出文件同一种格式。缓冲会清零；`path` 只用于错误信息。
pub(super) fn key_file_bytes(
    master: &MasterKey,
    path: &Path,
) -> Result<Zeroizing<Vec<u8>>, KeyError> {
    let mut file = KeyFile {
        format: KEY_FILE_FORMAT.to_string(),
        version: KEY_FILE_VERSION,
        key_id: master.key_id.clone(),
        suite: CipherSuite::StdV1,
        protection: Protection::Plain,
        created_at: now_rfc3339_millis(),
        master_key: BASE64_STANDARD.encode(master.key.as_slice()),
    };
    // 容量足够（约 300 字节），序列化过程中不会重新分配，也就不会把含密钥的旧缓冲留在释放后的堆上。
    let mut bytes = Zeroizing::new(Vec::with_capacity(1024));
    let serialized = serde_json::to_writer_pretty(&mut *bytes, &file);
    file.master_key.zeroize();
    serialized.map_err(|_| KeyError::format(path, "序列化失败"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// 读取并逐项校验任意位置的主密钥文件（`key import` 的来源、`key export` 写完后的读回校验）：限长读取，校验同 `master.key`，
/// 不检查所在目录的权限（备份常在 U 盘上）。
pub(crate) fn read_master_key_file(path: &Path) -> Result<MasterKey, KeyError> {
    if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(KeyError::format(
            path,
            "是符号链接，主密钥文件必须是普通文件",
        ));
    }
    let bytes = read_key_file(
        path,
        MASTER_KEY_WHAT,
        "确认文件路径正确；导入用的文件是 clairmap key export 导出的文件或备份的 master.key",
    )?;
    parse_master_key_file(path, &bytes)
}

/// 确保密钥目录存在，并在能限制访问的位置上只有当前用户可访问；返回所在位置的判定（不能限制访问时照常建出，由调用方提醒）。
///
/// 另一个进程可能正在同一个密钥目录里创建 `master.key`（并发的首次运行）。目录已经正确时 `ensure_private_dir` 只检查、
/// 不改写，不会去动对方正在发布的文件；检查或读回验证时仍会碰到它临时文件的出现与消失，偶尔得到瞬时的读写错误：
/// 此时若 `master.key` 已经被对方建好，就是“已存在”；否则短暂等待后重试几次。
fn ensure_key_dir(key_dir: &Path, master_path: &Path) -> Result<AccessControl, KeyError> {
    const ATTEMPTS: u32 = 4;
    let mut attempt = 1;
    loop {
        match ensure_private_dir(key_dir) {
            Ok(access) => return Ok(access),
            Err(error) => {
                if fs::symlink_metadata(master_path).is_ok() {
                    return Err(KeyError::already_exists(master_path, MASTER_KEY_WHAT));
                }
                if attempt >= ATTEMPTS || !is_transient(&error) {
                    return Err(KeyError::from_platform(key_dir, error));
                }
                attempt += 1;
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }
}

/// 可能只是与并发进程撞车的读写错误：条目刚好被删、被占用、权限在对象消失时报“拒绝”。
fn is_transient(error: &PlatformError) -> bool {
    let PlatformError::Io(source) = error else {
        return false;
    };
    matches!(
        source.kind(),
        io::ErrorKind::NotFound
            | io::ErrorKind::PermissionDenied
            | io::ErrorKind::ResourceBusy
            | io::ErrorKind::Interrupted
            | io::ErrorKind::WouldBlock
    ) || cfg!(windows) && matches!(source.raw_os_error(), Some(32 | 33))
}

/// 读取主密钥：检查密钥目录权限（`Error` 级发现拒绝），再逐项校验 `master.key`。
// 暂无非测试调用方：运行时经带提示的版本读取，目前只有测试直接调用。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn load_master_key(key_dir: &Path) -> Result<MasterKey, KeyError> {
    load_master_key_with_warnings(key_dir).map(|(master, _)| master)
}

/// 同 [`load_master_key`]，并返回权限检查中不影响读取的 `Warning` 级发现，供调用方展示。
// 暂无非测试调用方：运行时经密钥目录作用域读取，目前只有测试直接调用。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn load_master_key_with_warnings(
    key_dir: &Path,
) -> Result<(MasterKey, Vec<Finding>), KeyError> {
    load_master_key_scoped(key_dir, &|_| false)
}

/// 同 [`load_master_key_with_warnings`]，但权限检查不进入 `skip` 返回 `true` 的条目（数据目录与密钥目录重合时，
/// 数据目录里的条目不是密钥，不按密钥的要求检查）。
pub(crate) fn load_master_key_scoped(
    key_dir: &Path,
    skip: &dyn Fn(&Path) -> bool,
) -> Result<(MasterKey, Vec<Finding>), KeyError> {
    let report = check_private_dir_skipping(key_dir, skip)
        .map_err(|error| KeyError::from_platform(key_dir, error))?;
    let path = key_dir.join(MASTER_KEY_FILE);
    if !report.exists {
        return Err(KeyError::not_found(
            key_dir,
            "密钥目录",
            format!(
                "请用 --key-dir 或环境变量 CLAIRMAP_KEY_DIR 指向正确的密钥目录；若这是已有数据的环境，请用 clairmap key import 导入备份的主密钥文件（安装到 {}），不要重新初始化",
                path.display()
            ),
        ));
    }
    let warnings = gate_findings(key_dir, report.findings)?;

    if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(KeyError::Permission {
            path,
            codes: vec![if cfg!(windows) {
                code::IS_REPARSE_POINT
            } else {
                code::MODE_IS_SYMLINK
            }],
            fix: Some(
                "master.key 必须是真实文件，不能是符号链接；请把它替换为真实文件".to_string(),
            ),
        });
    }
    let bytes = read_key_file(
        &path,
        MASTER_KEY_WHAT,
        &format!(
            "若这是已有数据的环境，请用 clairmap key import 导入备份的主密钥文件（安装到 {}，导入前会核对它解得开已有数据）；不要重新初始化：新的主密钥无法解开旧数据",
            path.display()
        ),
    )?;
    let master = parse_master_key_file(&path, &bytes)?;
    Ok((master, warnings))
}

/// 修复已有密钥目录的权限：把它与其中的文件收紧为仅当前用户可访问，再重新检查。**只收紧、绝不放宽。**
///
/// 只在确有必要且收紧能解决时才动手：`master.key` 存在且是普通文件、权限检查有 `Error` 级发现、并且这些发现全都
/// 属于“收紧即可修复”的一类（属主不对、符号链接等收紧解决不了的不碰）。其余情形返回 `Ok(false)`，
/// 由随后的读取报出原本的错误。密钥目录在不能限制访问的位置上时检查不看权限、没有发现，同样返回 `Ok(false)`，什么也不动。
///
/// 收紧会改动目录内全部已有文件的权限，所以还要求目录里只有 `master.key`、导入的待补记标记、本模块的临时文件和属于数据目录的条目
/// （`skip` 为 `true` 的，数据目录与密钥目录重合时才有）；有本程序不认识的条目时返回 [`KeyError::UnrelatedFiles`]、不动任何东西
/// （与创建时“非空目录拒绝”的保护对应：`--key-dir` 误指到文档目录时，不得因为里面放了一份 `master.key` 就批量改权限）。
///
/// 返回 `Ok(true)` 表示做了修复且重新检查已通过；修复后仍有 `Error` 级发现则返回权限错误。
pub(crate) fn repair_key_dir_permissions(
    key_dir: &Path,
    skip: &dyn Fn(&Path) -> bool,
) -> Result<bool, KeyError> {
    let master_path = key_dir.join(MASTER_KEY_FILE);
    if !fs::symlink_metadata(&master_path).is_ok_and(|metadata| metadata.is_file()) {
        return Ok(false);
    }
    let report = check_private_dir_skipping(key_dir, skip)
        .map_err(|error| KeyError::from_platform(key_dir, error))?;
    if !report.exists || !all_errors_repairable(&report.findings) {
        return Ok(false);
    }
    let entries = fs::read_dir(key_dir).map_err(|error| KeyError::io(key_dir, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| KeyError::io(key_dir, error))?;
        let name = entry.file_name();
        if name == MASTER_KEY_FILE
            || name == KEY_IMPORT_PENDING_FILE
            || is_temp_file_name(&name)
            || skip(&entry.path())
        {
            continue;
        }
        return Err(KeyError::unrelated_files(key_dir, &name));
    }
    ensure_private_dir(key_dir).map_err(|error| KeyError::from_platform(key_dir, error))?;
    let after = check_private_dir_skipping(key_dir, skip)
        .map_err(|error| KeyError::from_platform(key_dir, error))?;
    gate_findings(key_dir, after.findings)?;
    Ok(true)
}

/// 权限检查结果的处理：有 `Error` 级发现就拒绝，否则把 `Warning` 级发现交还给调用方。
pub(super) fn gate_findings(dir: &Path, findings: Vec<Finding>) -> Result<Vec<Finding>, KeyError> {
    if has_error(&findings) {
        return Err(KeyError::permission(dir, &findings));
    }
    Ok(findings)
}

/// 字符串字段：直接落进会清零的缓冲。serde 派生的 `String` 字段在解析中途失败（多余字段、缺字段……）时
/// 随局部变量释放而不清零，主密钥的 base64 文本会留在堆里；这个类型把它收进 `Zeroizing`。
struct SecretText(Zeroizing<String>);

impl<'de> Deserialize<'de> for SecretText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TextVisitor;

        impl Visitor<'_> for TextVisitor {
            type Value = SecretText;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("字符串")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<SecretText, E> {
                Ok(SecretText(Zeroizing::new(value.to_owned())))
            }

            fn visit_string<E: de::Error>(self, value: String) -> Result<SecretText, E> {
                Ok(SecretText(Zeroizing::new(value)))
            }
        }

        deserializer.deserialize_string(TextVisitor)
    }
}

/// `master.key` 的线格式：与契约类型 [`KeyFile`] 字段一一对应，只有 `master_key` 换成会清零的 [`SecretText`]。
/// 字段增减由测试对照契约类型（`sec_002_master_key_wire_format_matches_the_contract_type`）。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireKeyFile {
    // 这些字段只在解析时校验，之后由本模块逐项核对。
    format: String,
    version: u32,
    key_id: String,
    suite: CipherSuite,
    protection: Protection,
    #[allow(dead_code)]
    created_at: String,
    master_key: SecretText,
}

/// 解析并逐项校验 `master.key` 的内容。
pub(super) fn parse_master_key_file(path: &Path, bytes: &[u8]) -> Result<MasterKey, KeyError> {
    let file: WireKeyFile = parse_key_json(path, bytes, KEY_FILE_FORMAT)?;
    // parse_key_json 已拒绝其他版本、套件与保护方式；这里再核对一次类型化的结果（纵深防御，防止信封检查被改动时漏过）。
    // 带着密钥文本的 `file` 在各条返回路径上随局部变量释放，`SecretText` 会清零。
    if file.version != KEY_FILE_VERSION {
        return Err(KeyError::unsupported(
            path,
            "文件版本",
            file.version.to_string(),
        ));
    }
    if file.suite != CipherSuite::StdV1 {
        return Err(KeyError::unsupported(path, "算法套件", "gm-v1"));
    }
    if file.protection != Protection::Plain {
        return Err(KeyError::unsupported(path, "保护方式", "非 none"));
    }
    if file.format != KEY_FILE_FORMAT {
        return Err(KeyError::format(
            path,
            "format 字段不符，这不是预期类型的文件",
        ));
    }
    if !is_key_id(&file.key_id) {
        return Err(KeyError::format(path, "key_id 不是 16 位小写十六进制"));
    }

    let key = decode_master_key(path, file.master_key.0.as_bytes())?;
    let master = MasterKey::new(key);
    if master.key_id != file.key_id {
        return Err(KeyError::format(path, "key_id 与主密钥不一致"));
    }
    Ok(master)
}

/// base64 文本 → 32 字节主密钥。解码结果先放进会清零的缓冲（`decode` 返回的 `Vec` 在出错时不会清零已解出的前缀）。
fn decode_master_key(path: &Path, encoded: &[u8]) -> Result<Secret32, KeyError> {
    const NOT_32_BYTES: &str = "master_key 解码后不是 32 字节";
    // 过长的文本不拿去解码（缓冲放不下），也不可能是合法的 32 字节。
    if encoded.len() > DECODE_INPUT_LIMIT {
        return Err(KeyError::format(path, NOT_32_BYTES));
    }
    let mut buffer = Zeroizing::new([0u8; DECODE_BUFFER_LEN]);
    let written = BASE64_STANDARD
        .decode_slice(encoded, &mut *buffer)
        .map_err(|_| KeyError::format(path, "master_key 不是合法的 base64"))?;
    secret32_from_slice(&buffer[..written]).ok_or_else(|| KeyError::format(path, NOT_32_BYTES))
}
