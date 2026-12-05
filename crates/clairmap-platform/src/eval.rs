//! 权限与进程状态快照的纯函数评估：不做任何 I/O，所有平台都能编译，
//! 因此 Windows 的 ACL 规则可以在 Linux CI 上测，Unix 的模式位规则也可以在 Windows 开发机上测。
//! 读取快照的 I/O 在 `win.rs` / `unix.rs`。

use std::path::Path;

use crate::finding::{Finding, code};

/// 目录还是文件。目录的 ACE 还须可继承，否则新建文件不受保护。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dir,
    File,
}

// ---------- Windows ACL ----------

pub const ACE_TYPE_ACCESS_ALLOWED: u8 = 0;
pub const ACE_TYPE_ACCESS_DENIED: u8 = 1;
pub const OBJECT_INHERIT_ACE: u8 = 0x01;
pub const CONTAINER_INHERIT_ACE: u8 = 0x02;
pub const INHERIT_ONLY_ACE: u8 = 0x08;
/// FILE_ALL_ACCESS（含 STANDARD_RIGHTS_REQUIRED）。
pub const FILE_ALL_ACCESS: u32 = 0x001F_01FF;

/// 一条 ACE 的快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AceSnapshot {
    pub ace_type: u8,
    pub flags: u8,
    pub mask: u32,
    /// 字符串形式的 SID（`S-1-5-21-…`）；无法解析的 ACE 类型为 `?`。
    pub sid: String,
}

/// 一个对象的安全描述符快照（只含所有者与 DACL）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AclSnapshot {
    pub owner: Option<String>,
    /// 安全描述符是否带 DACL。没有 DACL 与 NULL DACL 都等于“所有人完全控制”。
    pub dacl_present: bool,
    pub dacl_is_null: bool,
    /// SE_DACL_PROTECTED：不再继承父对象的 ACE。
    pub protected: bool,
    pub aces: Vec<AceSnapshot>,
}

/// 修复建议的统一写法：先说 `clairmap init` 能修（它对已有的密钥目录只收紧、绝不放宽），再给等价的手动命令。
/// 多条命令各占一行（缩进四格），每一行都可以直接复制执行：命令之间没有适用于所有 shell 的分隔符。
fn repair_fix(commands: &[String]) -> String {
    with_commands("运行 clairmap init 修复权限，或手动执行：", commands)
}

/// 警告级发现的修复建议：`clairmap init` 只修复错误级的权限问题，所以这里只给手动命令；不处理也不影响使用。
fn warning_fix(commands: &[String]) -> String {
    with_commands("不影响使用；要消除这条警告，请手动执行：", commands)
}

fn with_commands(lead: &str, commands: &[String]) -> String {
    let mut text = String::from(lead);
    if let [only] = commands {
        text.push_str(only);
    } else {
        for command in commands {
            text.push_str("\n    ");
            text.push_str(command);
        }
    }
    text
}

/// 去掉末尾的路径分隔符：Windows 命令行里 `"D:\keys\"` 的反斜杠会转义后面的引号。
fn trimmed(dir: &Path) -> String {
    let text = dir.display().to_string();
    let trimmed = text.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        text
    } else {
        trimmed.to_string()
    }
}

/// 把密钥目录收紧为“只有当前用户、完全控制、可继承”的 Windows 命令（与 `clairmap init` 的修复等价，需依次执行）：
/// 先把目录自己显式加的授权清掉（`/reset`），再停用继承并只授当前用户，最后让目录里的文件与子目录重新继承（清掉它们显式加的授权）。
/// 路径与 SID 都是真实值，可以直接复制执行。
pub fn windows_repair_commands(dir: &Path, user_sid: &str) -> Vec<String> {
    let dir = trimmed(dir);
    vec![
        format!(r#"icacls "{dir}" /reset"#),
        format!(r#"icacls "{dir}" /inheritance:r /grant:r "*{user_sid}:(OI)(CI)F""#),
        format!(r#"icacls "{dir}\*" /reset /T"#),
    ]
}

/// 在 shell 里引用路径：单引号包裹，路径里的单引号写成 `'\''`。
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// 把密钥目录及其中文件收紧为仅当前用户可访问的 Unix 命令：去掉同组与其他用户的全部权限，保证属主可读写（目录可进入）。
pub fn unix_repair_command(dir: &Path) -> String {
    format!("chmod -R u+rwX,go-rwx {}", shell_quote(&trimmed(dir)))
}

/// 评估 Windows 对象：DACL 是否“只有当前用户一个 ACE、完全控制”（SEC-002）。
///
/// - `require_protected`：根目录要求断开继承；其下的子项继承而来，不要求。
/// - `root`：被检查的密钥目录（不是当前对象）：修复建议里的命令针对它，真实路径，不是占位符。
pub fn evaluate_acl(
    snapshot: &AclSnapshot,
    user_sid: &str,
    kind: Kind,
    require_protected: bool,
    root: &Path,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let fix = || repair_fix(&windows_repair_commands(root, user_sid));
    if !snapshot.dacl_present || snapshot.dacl_is_null {
        out.push(
            Finding::error(
                code::ACL_NO_DACL,
                "对象没有 DACL（NULL DACL），任何人都可完全控制",
            )
            .with_fix(fix()),
        );
        return out;
    }
    if require_protected && !snapshot.protected {
        out.push(
            Finding::error(
                code::ACL_NOT_PROTECTED,
                "DACL 未断开继承，会继承上级目录授予其他账户的权限",
            )
            .with_fix(fix()),
        );
    }
    let is_own_allow = |ace: &AceSnapshot| {
        ace.ace_type == ACE_TYPE_ACCESS_ALLOWED && ace.sid.eq_ignore_ascii_case(user_sid)
    };
    let foreign: Vec<String> = snapshot
        .aces
        .iter()
        .filter(|ace| !is_own_allow(ace))
        .map(|ace| format!("类型{} SID {} 权限0x{:X}", ace.ace_type, ace.sid, ace.mask))
        .collect();
    if !foreign.is_empty() {
        out.push(
            Finding::error(
                code::ACL_EXTRA_ACE,
                format!(
                    "DACL 含 {} 条当前用户以外的 ACE：{}",
                    foreign.len(),
                    foreign.join("；")
                ),
            )
            .with_fix(fix()),
        );
    }
    let own: Vec<&AceSnapshot> = snapshot
        .aces
        .iter()
        .filter(|ace| is_own_allow(ace))
        .collect();
    if own.is_empty() {
        out.push(
            Finding::error(
                code::ACL_NO_USER_ACE,
                "DACL 中没有当前用户的允许项，自己也无法访问",
            )
            .with_fix(fix()),
        );
    } else if own
        .iter()
        .all(|ace| ace.mask & FILE_ALL_ACCESS != FILE_ALL_ACCESS)
    {
        out.push(
            Finding::error(code::ACL_NOT_FULL_CONTROL, "当前用户没有完全控制权限").with_fix(fix()),
        );
    }
    if own.len() > 1 {
        out.push(
            Finding::warning(code::ACL_DUPLICATE_USER_ACE, "当前用户有多条重复的允许项")
                .with_fix(warning_fix(&windows_repair_commands(root, user_sid))),
        );
    }
    if kind == Kind::Dir && !own.is_empty() {
        let inheritable = own.iter().any(|ace| {
            ace.flags & OBJECT_INHERIT_ACE != 0
                && ace.flags & CONTAINER_INHERIT_ACE != 0
                && ace.flags & INHERIT_ONLY_ACE == 0
        });
        if !inheritable {
            out.push(
                Finding::error(
                    code::ACL_DIR_NOT_INHERITABLE,
                    "目录的授权不可继承，其中新建的文件不会受同样保护",
                )
                .with_fix(fix()),
            );
        }
    }
    if let Some(owner) = &snapshot.owner
        && !owner.eq_ignore_ascii_case(user_sid)
    {
        out.push(
            Finding::warning(
                code::ACL_OWNER_MISMATCH,
                format!("所有者是 {owner} 而不是当前用户；所有者始终可改写权限"),
            )
            .with_fix("以普通（非提升）权限重新创建该目录，或接受管理员为所有者"),
        );
    }
    out
}

// ---------- Unix 权限位 ----------

/// Unix 对象的快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeSnapshot {
    /// st_mode 的低 12 位（含 setuid / setgid / sticky）。
    pub mode: u32,
    pub uid: u32,
    pub is_symlink: bool,
}

/// 评估 Unix 对象：目录 0700、文件 0600；属主是当前有效用户；不是符号链接（SEC-002）。
///
/// `root` 是被检查的密钥目录：修复建议里的命令针对它，是真实路径，不是占位符。
pub fn evaluate_mode(snapshot: &ModeSnapshot, euid: u32, kind: Kind, root: &Path) -> Vec<Finding> {
    let mut out = Vec::new();
    if snapshot.is_symlink {
        out.push(
            Finding::error(
                code::MODE_IS_SYMLINK,
                "路径是符号链接，无法保证权限落在真实对象上",
            )
            .with_fix("把密钥目录放在真实目录上，或用 --key-dir 指向真实路径"),
        );
        return out;
    }
    let expected: u32 = match kind {
        Kind::Dir => 0o700,
        Kind::File => 0o600,
    };
    let actual = snapshot.mode & 0o7777;
    if actual & 0o077 != 0 {
        out.push(
            Finding::error(
                code::MODE_TOO_OPEN,
                format!("权限为 {actual:04o}，同组或其他用户可访问（应为 {expected:04o}）"),
            )
            .with_fix(repair_fix(&[unix_repair_command(root)])),
        );
    } else if actual != expected {
        out.push(
            Finding::warning(
                code::MODE_NOT_EXACT,
                format!("权限为 {actual:04o}，期望 {expected:04o}"),
            )
            .with_fix(warning_fix(&[unix_repair_command(root)])),
        );
    }
    if snapshot.uid != euid {
        out.push(
            Finding::error(
                code::MODE_OWNER_MISMATCH,
                format!("属主 uid={} 不是当前有效用户 uid={euid}", snapshot.uid),
            )
            .with_fix(format!(
                "clairmap init 不会改属主；请以拥有者身份操作，或手动执行：sudo chown -R \"$(id -u)\" {}，或换一个当前用户拥有的目录",
                shell_quote(&trimmed(root))
            )),
        );
    }
    out
}

/// 刚新建的私有目录或文件读回之后的判定（SEC-002）：必须恰好是 0700 / 0600、属主是当前有效用户，任何不符都是错误。
///
/// 与 [`evaluate_mode`] 不同，“不是恰好 0700 / 0600”在这里也是错误：权限是刚刚设的，读回不一致说明文件系统没有按要求执行
/// （例如判定表里没有、却像 vfat、exfat 那样对属主的 chmod 返回成功而不生效的文件系统；判定表里有的这类文件系统不走到读回）。
/// 这时 `clairmap init` 修不了，修复建议是换一个位置。只用于能限制访问的文件系统上新建的东西。
pub fn evaluate_created_mode(snapshot: &ModeSnapshot, euid: u32, kind: Kind) -> Vec<Finding> {
    let mut out = Vec::new();
    let fix =
        "所在文件系统没有按要求设置权限：换到本机的 ext4、XFS、Btrfs、APFS 等文件系统上的目录";
    if snapshot.is_symlink {
        out.push(Finding::error(code::MODE_IS_SYMLINK, "新建的路径读回时是符号链接").with_fix(fix));
        return out;
    }
    let expected: u32 = match kind {
        Kind::Dir => 0o700,
        Kind::File => 0o600,
    };
    let actual = snapshot.mode & 0o7777;
    if actual != expected {
        let code = if actual & 0o077 != 0 {
            code::MODE_TOO_OPEN
        } else {
            code::MODE_NOT_EXACT
        };
        out.push(
            Finding::error(
                code,
                format!("新建后读回的权限为 {actual:04o}，不是 {expected:04o}"),
            )
            .with_fix(fix),
        );
    }
    if snapshot.uid != euid {
        out.push(
            Finding::error(
                code::MODE_OWNER_MISMATCH,
                format!(
                    "新建后读回的属主 uid={} 不是当前有效用户 uid={euid}",
                    snapshot.uid
                ),
            )
            .with_fix(fix),
        );
    }
    out
}

// ---------- 进程加固状态（SEC-008）----------

pub const SEM_FAILCRITICALERRORS: u32 = 0x0001;
pub const SEM_NOGPFAULTERRORBOX: u32 = 0x0002;
pub const SEM_NOOPENFILEERRORBOX: u32 = 0x8000;
/// WER_FAULT_REPORTING_FLAG_NOHEAP。
pub const WER_FLAG_NOHEAP: u32 = 0x0001;

/// Windows 进程当前的转储相关状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsHardeningState {
    /// GetErrorMode 的结果。
    pub error_mode: u32,
    /// WerGetFlags 的结果；调用失败为 `None`。
    pub wer_flags: Option<u32>,
    /// 当前未处理异常过滤器是否就是本 crate 安装的终止型过滤器。
    pub own_filter_installed: bool,
}

/// 评估 Windows 进程是否已加固：SetErrorMode 是核心措施，WER 标志与终止型过滤器是补充。
pub fn evaluate_windows_hardening(state: &WindowsHardeningState) -> Vec<Finding> {
    let mut out = Vec::new();
    if state.error_mode & SEM_NOGPFAULTERRORBOX == 0 {
        out.push(
            Finding::error(
                code::HARDEN_ERROR_MODE,
                "进程未设置 SEM_NOGPFAULTERRORBOX，崩溃时会进入 Windows 错误报告",
            )
            .with_fix("确认程序入口第一行调用了 harden_process()"),
        );
    } else {
        let others = SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX;
        if state.error_mode & others != others {
            out.push(
                Finding::warning(
                    code::HARDEN_ERROR_MODE,
                    "进程错误模式缺少 SEM_FAILCRITICALERRORS 或 SEM_NOOPENFILEERRORBOX，出错时可能弹出系统对话框",
                )
                .with_fix("确认程序入口第一行调用了 harden_process()"),
            );
        }
    }
    match state.wer_flags {
        Some(flags) if flags & WER_FLAG_NOHEAP != 0 => {}
        Some(_) => out.push(
            Finding::error(
                code::HARDEN_WER_FLAGS,
                "WER 标志缺少 NOHEAP，快速失败类崩溃的转储可能含堆内存",
            )
            .with_fix("确认程序入口第一行调用了 harden_process()"),
        ),
        None => out.push(Finding::error(
            code::HARDEN_WER_FLAGS,
            "读取 WER 标志失败，无法确认崩溃转储是否已关闭",
        )),
    }
    if !state.own_filter_installed {
        out.push(
            Finding::warning(
                code::HARDEN_FILTER_MISSING,
                "未处理异常过滤器不是本进程安装的那个（未安装或被其他组件替换），崩溃可能绕过终止逻辑",
            )
            .with_fix("在加载第三方原生库（PDFium、ONNX Runtime 等）之后再调用一次 harden_process()"),
        );
    }
    out
}

/// Unix 进程当前的转储相关状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnixHardeningState {
    /// RLIMIT_CORE 的软限制为 0；读取失败按 `false` 处理。
    pub core_limit_is_zero: bool,
    /// Linux：进程是否仍可转储（PR_GET_DUMPABLE != 0）；其他系统没有此概念，为 `None`。
    pub dumpable: Option<bool>,
}

/// 评估 Unix 进程是否已加固。
pub fn evaluate_unix_hardening(state: &UnixHardeningState) -> Vec<Finding> {
    let mut out = Vec::new();
    if !state.core_limit_is_zero {
        out.push(
            Finding::error(
                code::HARDEN_RLIMIT_CORE,
                "RLIMIT_CORE 不为 0，崩溃可能写出核心转储",
            )
            .with_fix("确认程序入口第一行调用了 harden_process()"),
        );
    }
    if state.dumpable == Some(true) {
        out.push(
            Finding::error(
                code::HARDEN_DUMPABLE,
                "进程仍是可转储状态（PR_GET_DUMPABLE != 0）",
            )
            .with_fix("确认程序入口第一行调用了 harden_process()；dumpable 在 execve 后重置，每个可执行文件都要各自调用"),
        );
    }
    out
}

// ---------- Windows：系统级 LocalDumps ----------

/// 系统为“崩溃时落转储”开的 WER LocalDumps 配置（HKLM，只有管理员能改）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDumpsConfig {
    /// 0 自定义、1 迷你、2 完整；未写时系统默认 1。
    pub dump_type: u32,
    /// 是否是针对本程序的单独配置（而不是全局配置）。
    pub per_app: bool,
}

/// 评估系统是否为本程序开了“崩溃时落转储”。
///
/// 进程内加固挡不住所有路径（快速失败类崩溃仍会拉起 WerFault），所以这种配置存在时必须提示。
/// `None` 表示未配置。
pub fn evaluate_local_dumps(found: Option<LocalDumpsConfig>) -> Vec<Finding> {
    let Some(config) = found else {
        return Vec::new();
    };
    let kind = match config.dump_type {
        2 => "完整转储（含全部进程内存，会带出明文）",
        0 => "自定义转储",
        _ => "迷你转储",
    };
    let scope = if config.per_app {
        "针对本程序"
    } else {
        "全局"
    };
    vec![
        Finding::warning(
            code::WER_LOCAL_DUMPS,
            format!(
                "系统启用了 WER LocalDumps（{scope}，{kind}）；崩溃时可能在本机落下含内存的转储文件"
            ),
        )
        .with_fix(
            r"在处理敏感资料的机器上由管理员删除 HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps 配置，或为本程序单独设置 DumpType=1 并限制 DumpFolder 的访问权限",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finding::has_error;

    const ME: &str = "S-1-5-21-1-2-3-1001";

    fn keys() -> &'static Path {
        Path::new("keys")
    }

    fn good_dir() -> AclSnapshot {
        AclSnapshot {
            owner: Some(ME.into()),
            dacl_present: true,
            dacl_is_null: false,
            protected: true,
            aces: vec![AceSnapshot {
                ace_type: ACE_TYPE_ACCESS_ALLOWED,
                flags: OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                mask: FILE_ALL_ACCESS,
                sid: ME.into(),
            }],
        }
    }

    fn codes(findings: &[Finding]) -> Vec<&'static str> {
        findings.iter().map(|finding| finding.code).collect()
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_acl_single_user_ace_is_ok() {
        assert!(evaluate_acl(&good_dir(), ME, Kind::Dir, true, keys()).is_empty());
    }

    #[test]
    fn sec_002_acl_sid_comparison_ignores_case() {
        let mut snapshot = good_dir();
        snapshot.owner = Some(ME.to_ascii_lowercase());
        snapshot.aces[0].sid = ME.to_ascii_lowercase();
        assert!(evaluate_acl(&snapshot, ME, Kind::Dir, true, keys()).is_empty());
    }

    #[test]
    fn sec_002_acl_unprotected_and_extra_aces_are_errors() {
        let mut snapshot = good_dir();
        snapshot.protected = false;
        snapshot.aces.push(AceSnapshot {
            ace_type: ACE_TYPE_ACCESS_ALLOWED,
            flags: 0,
            mask: 0x1200A9,
            sid: "S-1-5-32-545".into(),
        });
        let found = evaluate_acl(&snapshot, ME, Kind::Dir, true, keys());
        assert_eq!(codes(&found), ["ACL_NOT_PROTECTED", "ACL_EXTRA_ACE"]);
        assert!(found.iter().all(|finding| finding.fix.is_some()));
        // 子项继承而来，不要求自己受保护。
        let child = evaluate_acl(&snapshot, ME, Kind::Dir, false, keys());
        assert_eq!(codes(&child), ["ACL_EXTRA_ACE"]);
    }

    #[test]
    fn sec_002_acl_null_dacl_is_error() {
        let snapshot = AclSnapshot {
            dacl_is_null: true,
            ..good_dir()
        };
        assert_eq!(
            codes(&evaluate_acl(&snapshot, ME, Kind::Dir, true, keys())),
            ["ACL_NO_DACL"]
        );
        let missing = AclSnapshot {
            dacl_present: false,
            ..good_dir()
        };
        assert_eq!(
            codes(&evaluate_acl(&missing, ME, Kind::File, false, keys())),
            ["ACL_NO_DACL"]
        );
    }

    #[test]
    fn sec_002_acl_deny_ace_for_user_is_not_counted_as_access() {
        let mut snapshot = good_dir();
        snapshot.aces[0].ace_type = ACE_TYPE_ACCESS_DENIED;
        let found = codes(&evaluate_acl(&snapshot, ME, Kind::Dir, true, keys()));
        assert!(found.contains(&"ACL_EXTRA_ACE") && found.contains(&"ACL_NO_USER_ACE"));
    }

    #[test]
    fn sec_002_acl_dir_ace_must_be_inheritable_but_file_need_not() {
        let mut snapshot = good_dir();
        snapshot.aces[0].flags = 0;
        assert_eq!(
            codes(&evaluate_acl(&snapshot, ME, Kind::Dir, true, keys())),
            ["ACL_DIR_NOT_INHERITABLE"]
        );
        assert!(evaluate_acl(&snapshot, ME, Kind::File, false, keys()).is_empty());
        snapshot.aces[0].flags = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE | INHERIT_ONLY_ACE;
        assert_eq!(
            codes(&evaluate_acl(&snapshot, ME, Kind::Dir, true, keys())),
            ["ACL_DIR_NOT_INHERITABLE"]
        );
        // 只继承到文件、不继承到子目录，同样不合格。
        snapshot.aces[0].flags = OBJECT_INHERIT_ACE;
        assert_eq!(
            codes(&evaluate_acl(&snapshot, ME, Kind::Dir, true, keys())),
            ["ACL_DIR_NOT_INHERITABLE"]
        );
    }

    #[test]
    fn sec_002_acl_partial_rights_are_not_full_control() {
        let mut snapshot = good_dir();
        snapshot.aces[0].mask = 0x1200A9; // 读与执行
        assert_eq!(
            codes(&evaluate_acl(&snapshot, ME, Kind::Dir, true, keys())),
            ["ACL_NOT_FULL_CONTROL"]
        );
    }

    #[test]
    fn sec_002_acl_duplicate_user_ace_is_only_a_warning() {
        let mut snapshot = good_dir();
        snapshot.aces.push(snapshot.aces[0].clone());
        let found = evaluate_acl(&snapshot, ME, Kind::Dir, true, keys());
        assert_eq!(codes(&found), ["ACL_DUPLICATE_USER_ACE"]);
        assert!(!has_error(&found));
        // 警告也附修复建议：不影响使用，手动命令是真实路径；绝不建议删除密钥目录。
        let fix = found[0].fix.clone().expect("警告也附修复建议");
        assert!(
            fix.starts_with("不影响使用；要消除这条警告，请手动执行："),
            "{fix}"
        );
        assert!(fix.contains(r#"icacls "keys" /reset"#), "{fix}");
        assert!(!fix.contains("删除"), "{fix}");
    }

    #[test]
    fn sec_002_acl_foreign_owner_is_warning_not_error() {
        let mut snapshot = good_dir();
        snapshot.owner = Some("S-1-5-32-544".into());
        let found = evaluate_acl(&snapshot, ME, Kind::Dir, true, keys());
        assert_eq!(codes(&found), ["ACL_OWNER_MISMATCH"]);
        assert!(!has_error(&found));
    }

    #[test]
    fn sec_002_mode_dir_0700_and_file_0600_ok() {
        let dir = ModeSnapshot {
            mode: 0o700,
            uid: 1000,
            is_symlink: false,
        };
        let file = ModeSnapshot {
            mode: 0o600,
            uid: 1000,
            is_symlink: false,
        };
        assert!(evaluate_mode(&dir, 1000, Kind::Dir, keys()).is_empty());
        assert!(evaluate_mode(&file, 1000, Kind::File, keys()).is_empty());
    }

    #[test]
    fn sec_002_mode_group_or_other_access_is_error() {
        for mode in [0o755, 0o750, 0o707, 0o644, 0o660, 0o777] {
            let snapshot = ModeSnapshot {
                mode,
                uid: 1000,
                is_symlink: false,
            };
            let kind = if mode & 0o100 != 0 {
                Kind::Dir
            } else {
                Kind::File
            };
            assert_eq!(
                codes(&evaluate_mode(&snapshot, 1000, kind, keys())),
                ["MODE_TOO_OPEN"],
                "{mode:o}"
            );
        }
    }

    #[test]
    fn sec_002_mode_owner_and_symlink_checks() {
        let snapshot = ModeSnapshot {
            mode: 0o700,
            uid: 0,
            is_symlink: false,
        };
        assert_eq!(
            codes(&evaluate_mode(&snapshot, 1000, Kind::Dir, keys())),
            ["MODE_OWNER_MISMATCH"]
        );
        let link = ModeSnapshot {
            mode: 0o777,
            uid: 1000,
            is_symlink: true,
        };
        assert_eq!(
            codes(&evaluate_mode(&link, 1000, Kind::Dir, keys())),
            ["MODE_IS_SYMLINK"]
        );
        let read_only = ModeSnapshot {
            mode: 0o400,
            uid: 1000,
            is_symlink: false,
        };
        let found = evaluate_mode(&read_only, 1000, Kind::File, keys());
        assert_eq!(codes(&found), ["MODE_NOT_EXACT"]);
        assert!(!has_error(&found));
        let fix = found[0].fix.clone().expect("警告也附修复建议");
        assert!(fix.ends_with("chmod -R u+rwX,go-rwx 'keys'"), "{fix}");
        assert!(!fix.contains("删除"), "{fix}");
        // setuid / sticky 位不是 0600，只给警告。
        let sticky = ModeSnapshot {
            mode: 0o1700,
            uid: 1000,
            is_symlink: false,
        };
        assert_eq!(
            codes(&evaluate_mode(&sticky, 1000, Kind::Dir, keys())),
            ["MODE_NOT_EXACT"]
        );
    }

    /// 新建后读回：恰好 0700 / 0600 且属主是自己才算成功；vfat / exfat 上实测读回过的 0755、0644、0777、0700（文件）都是错误。
    // REQ: SEC-002
    #[test]
    fn sec_002_created_objects_must_read_back_exactly_private_and_owned() {
        let snapshot = |mode, uid| ModeSnapshot {
            mode,
            uid,
            is_symlink: false,
        };
        assert!(evaluate_created_mode(&snapshot(0o700, 1000), 1000, Kind::Dir).is_empty());
        assert!(evaluate_created_mode(&snapshot(0o600, 1000), 1000, Kind::File).is_empty());
        for (mode, kind, expected) in [
            (0o755, Kind::Dir, "MODE_TOO_OPEN"),
            (0o777, Kind::Dir, "MODE_TOO_OPEN"),
            (0o755, Kind::File, "MODE_TOO_OPEN"),
            (0o644, Kind::File, "MODE_TOO_OPEN"),
            (0o777, Kind::File, "MODE_TOO_OPEN"),
            // FAT 以 umask=077 挂载时文件显示为 0700：没有向他人开放，但也不是刚设的 0600。
            (0o700, Kind::File, "MODE_NOT_EXACT"),
            (0o500, Kind::Dir, "MODE_NOT_EXACT"),
            (0o400, Kind::File, "MODE_NOT_EXACT"),
        ] {
            let found = evaluate_created_mode(&snapshot(mode, 1000), 1000, kind);
            assert_eq!(codes(&found), [expected], "{mode:o} {kind:?}");
            assert!(has_error(&found), "读回不符一律是错误：{mode:o}");
            assert!(found[0].fix.is_some());
            assert!(
                !found[0]
                    .fix
                    .as_deref()
                    .unwrap_or_default()
                    .contains("clairmap init"),
                "收紧修不了这种情形，不能建议 clairmap init"
            );
        }
        // 属主不对（如 umask=000 的 root 卷上以 nobody 新建）：与权限位的问题分开报。
        let found = evaluate_created_mode(&snapshot(0o777, 0), 65534, Kind::File);
        assert_eq!(codes(&found), ["MODE_TOO_OPEN", "MODE_OWNER_MISMATCH"]);
        let link = ModeSnapshot {
            mode: 0o777,
            uid: 1000,
            is_symlink: true,
        };
        assert_eq!(
            codes(&evaluate_created_mode(&link, 1000, Kind::Dir)),
            ["MODE_IS_SYMLINK"]
        );
    }

    // REQ: PLT-011
    #[test]
    fn plt_011_permission_fixes_name_the_real_directory_and_init_and_have_no_placeholders() {
        let dir = Path::new(r"D:\用户 数据\keys");
        // 每一种 Windows 的 Error 级发现：全都附修复建议，建议里是真实路径与真实 SID。
        let mut broken = good_dir();
        broken.protected = false;
        broken.aces.push(AceSnapshot {
            ace_type: ACE_TYPE_ACCESS_ALLOWED,
            flags: 0,
            mask: 0x1200A9,
            sid: "S-1-5-32-545".into(),
        });
        let mut weak = good_dir();
        weak.aces[0].mask = 0x1200A9;
        weak.aces[0].flags = 0;
        let mut denied = good_dir();
        denied.aces[0].ace_type = ACE_TYPE_ACCESS_DENIED;
        let null = AclSnapshot {
            dacl_is_null: true,
            ..good_dir()
        };
        let mut seen = Vec::new();
        for snapshot in [&broken, &weak, &denied, &null] {
            for finding in evaluate_acl(snapshot, ME, Kind::Dir, true, dir) {
                let fix = finding.fix.clone().unwrap_or_default();
                assert!(
                    finding.severity != crate::finding::Severity::Error
                        || finding.is_repairable_error(),
                    "{finding}"
                );
                if finding.severity == crate::finding::Severity::Error {
                    assert!(
                        fix.starts_with("运行 clairmap init 修复权限，或手动执行："),
                        "{fix}"
                    );
                    assert!(
                        fix.contains(r#"icacls "D:\用户 数据\keys" /reset"#),
                        "{fix}"
                    );
                    assert!(fix.contains(&format!(r#""*{ME}:(OI)(CI)F""#)), "{fix}");
                    assert!(
                        fix.contains(r#"icacls "D:\用户 数据\keys\*" /reset /T"#),
                        "{fix}"
                    );
                    assert!(!fix.contains('<') && !fix.contains('>'), "占位符：{fix}");
                    seen.push(finding.code);
                }
            }
        }
        for expected in [
            "ACL_NO_DACL",
            "ACL_NOT_PROTECTED",
            "ACL_EXTRA_ACE",
            "ACL_NO_USER_ACE",
            "ACL_NOT_FULL_CONTROL",
            "ACL_DIR_NOT_INHERITABLE",
        ] {
            assert!(seen.contains(&expected), "{expected} 没有被覆盖：{seen:?}");
        }

        // Unix：同一份修复文本，路径是真实路径。
        let open = ModeSnapshot {
            mode: 0o644,
            uid: 1000,
            is_symlink: false,
        };
        let found = evaluate_mode(&open, 1000, Kind::File, Path::new("/home/u/.clairmap/"));
        let fix = found[0].fix.clone().expect("有修复建议");
        assert!(fix.contains("clairmap init"), "{fix}");
        assert!(
            fix.ends_with("chmod -R u+rwX,go-rwx '/home/u/.clairmap'"),
            "{fix}"
        );
        assert!(!fix.contains("<路径>"), "{fix}");
    }

    #[test]
    fn plt_011_repair_commands_quote_paths_safely() {
        // 末尾的反斜杠会转义命令行里的引号，必须去掉；根目录之类去掉后为空的路径保持原样。
        assert_eq!(
            windows_repair_commands(Path::new(r"C:\keys\"), ME),
            [
                r#"icacls "C:\keys" /reset"#.to_string(),
                format!(r#"icacls "C:\keys" /inheritance:r /grant:r "*{ME}:(OI)(CI)F""#),
                r#"icacls "C:\keys\*" /reset /T"#.to_string(),
            ]
        );
        // 多条命令各占一行（直接复制整行即可执行），行内没有 shell 特定的分隔符；单条命令接在冒号后面。
        let fix = repair_fix(&windows_repair_commands(Path::new(r"C:\keys"), ME));
        let lines: Vec<&str> = fix.lines().collect();
        assert_eq!(lines.len(), 4, "{fix}");
        assert_eq!(lines[0], "运行 clairmap init 修复权限，或手动执行：");
        assert!(
            lines[1..]
                .iter()
                .all(|line| line.starts_with("    icacls ") && !line.contains(['；', ';', '&'])),
            "{fix}"
        );
        assert_eq!(
            repair_fix(&["chmod -R u+rwX,go-rwx '/k'".to_string()]),
            "运行 clairmap init 修复权限，或手动执行：chmod -R u+rwX,go-rwx '/k'"
        );
        // 单引号写成 '\''，空格与 $ 不会被 shell 展开。
        assert_eq!(
            unix_repair_command(Path::new("/tmp/it's $HOME")),
            r"chmod -R u+rwX,go-rwx '/tmp/it'\''s $HOME'"
        );
        // 属主不对：clairmap init 修不了，建议里要说清楚，并给真实路径的命令。
        let stranger = ModeSnapshot {
            mode: 0o700,
            uid: 0,
            is_symlink: false,
        };
        let found = evaluate_mode(&stranger, 1000, Kind::Dir, Path::new("/srv/keys"));
        let fix = found[0].fix.clone().expect("有修复建议");
        assert!(
            fix.contains("不会改属主") && fix.contains("'/srv/keys'"),
            "{fix}"
        );
        assert!(!found[0].is_repairable_error());
    }

    // REQ: SEC-008
    #[test]
    fn sec_008_windows_hardening_state_is_judged_by_error_mode_first() {
        let full = WindowsHardeningState {
            error_mode: SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX,
            wer_flags: Some(WER_FLAG_NOHEAP | 0x20),
            own_filter_installed: true,
        };
        assert!(evaluate_windows_hardening(&full).is_empty());

        let bare = WindowsHardeningState {
            error_mode: 0,
            wer_flags: Some(0),
            own_filter_installed: false,
        };
        assert_eq!(
            codes(&evaluate_windows_hardening(&bare)),
            [
                "HARDEN_ERROR_MODE",
                "HARDEN_WER_FLAGS",
                "HARDEN_FILTER_MISSING"
            ]
        );

        // 核心措施到位但缺两个界面类标志：只警告；过滤器被别的组件替换：只警告。
        let partial = WindowsHardeningState {
            error_mode: SEM_NOGPFAULTERRORBOX,
            wer_flags: Some(WER_FLAG_NOHEAP),
            own_filter_installed: false,
        };
        let found = evaluate_windows_hardening(&partial);
        assert_eq!(
            codes(&found),
            ["HARDEN_ERROR_MODE", "HARDEN_FILTER_MISSING"]
        );
        assert!(!has_error(&found));

        let unreadable = WindowsHardeningState {
            wer_flags: None,
            ..full
        };
        let found = evaluate_windows_hardening(&unreadable);
        assert_eq!(codes(&found), ["HARDEN_WER_FLAGS"]);
        assert!(has_error(&found));
    }

    #[test]
    fn sec_008_unix_hardening_state_checks_core_limit_and_dumpable() {
        let hardened = UnixHardeningState {
            core_limit_is_zero: true,
            dumpable: Some(false),
        };
        assert!(evaluate_unix_hardening(&hardened).is_empty());
        let macos = UnixHardeningState {
            core_limit_is_zero: true,
            dumpable: None,
        };
        assert!(evaluate_unix_hardening(&macos).is_empty());
        let open = UnixHardeningState {
            core_limit_is_zero: false,
            dumpable: Some(true),
        };
        assert_eq!(
            codes(&evaluate_unix_hardening(&open)),
            ["HARDEN_RLIMIT_CORE", "HARDEN_DUMPABLE"]
        );
    }

    // REQ: PLT-011
    #[test]
    fn plt_011_local_dumps_finding_depends_on_configuration() {
        assert!(evaluate_local_dumps(None).is_empty());
        let full = evaluate_local_dumps(Some(LocalDumpsConfig {
            dump_type: 2,
            per_app: false,
        }));
        assert_eq!(codes(&full), ["WER_LOCAL_DUMPS"]);
        assert!(full[0].message.contains("完整转储") && full[0].message.contains("全局"));
        assert!(full[0].fix.is_some());
        let mini = evaluate_local_dumps(Some(LocalDumpsConfig {
            dump_type: 1,
            per_app: true,
        }));
        assert!(mini[0].message.contains("针对本程序") && mini[0].message.contains("迷你转储"));
    }
}
