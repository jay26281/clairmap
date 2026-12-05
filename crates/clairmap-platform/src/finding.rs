//! 自检发现项：`doctor` 的一行输出（PLT-011：每个异常项附修复建议）。
//!
//! 发现项的 `code` 是稳定的机器可读编码，进入 `doctor` 的 JSON 输出，改名等同于破坏性变更。

use std::fmt;
use std::path::{Path, PathBuf};

/// 稳定的发现编码。
pub mod code {
    // ---- Windows ACL（SEC-002）----
    /// 对象没有 DACL（NULL DACL），任何人都可完全控制。
    pub const ACL_NO_DACL: &str = "ACL_NO_DACL";
    /// 根目录的 DACL 没有断开继承。
    pub const ACL_NOT_PROTECTED: &str = "ACL_NOT_PROTECTED";
    /// DACL 含当前用户以外的 ACE（或拒绝型 ACE）。
    pub const ACL_EXTRA_ACE: &str = "ACL_EXTRA_ACE";
    /// DACL 中没有当前用户的允许项。
    pub const ACL_NO_USER_ACE: &str = "ACL_NO_USER_ACE";
    /// 当前用户的允许项不是完全控制。
    pub const ACL_NOT_FULL_CONTROL: &str = "ACL_NOT_FULL_CONTROL";
    /// 当前用户有多条重复的允许项（无害，只警告）。
    pub const ACL_DUPLICATE_USER_ACE: &str = "ACL_DUPLICATE_USER_ACE";
    /// 目录的授权不可继承到文件与子目录。
    pub const ACL_DIR_NOT_INHERITABLE: &str = "ACL_DIR_NOT_INHERITABLE";
    /// 所有者不是当前用户（提升权限创建时常见，只警告）。
    pub const ACL_OWNER_MISMATCH: &str = "ACL_OWNER_MISMATCH";
    /// 所在的文件系统不能把访问限制到当前用户（没有访问控制，或无法确认）。平台层的检查不报它（判定在
    /// [`crate::CheckReport::access`]），由调用方作为警告给出：`doctor` 的发现项、`init` 与 `key import`、`key export` 的警告。
    pub const NO_ACL_SUPPORT: &str = "NO_ACL_SUPPORT";
    /// 路径（或其下的子项）是符号链接或联接点。
    pub const IS_REPARSE_POINT: &str = "IS_REPARSE_POINT";

    // ---- Unix 权限位（SEC-002）----
    /// 同组或其他用户有访问权限。
    pub const MODE_TOO_OPEN: &str = "MODE_TOO_OPEN";
    /// 权限位不是期望的 0700 / 0600，但没有向组或其他用户开放（只警告）。
    pub const MODE_NOT_EXACT: &str = "MODE_NOT_EXACT";
    /// 属主不是当前有效用户。
    pub const MODE_OWNER_MISMATCH: &str = "MODE_OWNER_MISMATCH";
    /// 路径是符号链接。
    pub const MODE_IS_SYMLINK: &str = "MODE_IS_SYMLINK";

    // ---- 目录检查通用 ----
    /// 路径存在但不是目录。
    pub const NOT_A_DIRECTORY: &str = "NOT_A_DIRECTORY";
    /// 目录嵌套过深，未继续检查。
    pub const TOO_DEEP: &str = "TOO_DEEP";

    // ---- 位置分析（PLT-007）----
    /// 密钥目录与数据目录是同一个目录。
    pub const KEY_DIR_SAME_AS_DATA_DIR: &str = "KEY_DIR_SAME_AS_DATA_DIR";
    /// 密钥目录位于数据目录之内。
    pub const KEY_DIR_IN_DATA_DIR: &str = "KEY_DIR_IN_DATA_DIR";
    /// 数据目录位于密钥目录之内。
    pub const DATA_DIR_IN_KEY_DIR: &str = "DATA_DIR_IN_KEY_DIR";
    /// 疑似位于云同步目录：只命中环境变量或目录名启发式。
    pub const CLOUD_SYNC_SUSPECTED: &str = "CLOUD_SYNC_SUSPECTED";
    /// 确认位于云同步目录：系统云文件 API 报告该路径属于同步根。
    pub const CLOUD_SYNC_CONFIRMED: &str = "CLOUD_SYNC_CONFIRMED";

    // ---- 进程加固（SEC-008）----
    /// Windows：进程未设置 SEM_NOGPFAULTERRORBOX 等错误模式。
    pub const HARDEN_ERROR_MODE: &str = "HARDEN_ERROR_MODE";
    /// Windows：WER 标志缺少 NOHEAP。
    pub const HARDEN_WER_FLAGS: &str = "HARDEN_WER_FLAGS";
    /// Windows：终止型未处理异常过滤器不是本进程安装的那个。
    pub const HARDEN_FILTER_MISSING: &str = "HARDEN_FILTER_MISSING";
    /// Unix：RLIMIT_CORE 不为 0。
    pub const HARDEN_RLIMIT_CORE: &str = "HARDEN_RLIMIT_CORE";
    /// Linux：进程仍是可转储状态。
    pub const HARDEN_DUMPABLE: &str = "HARDEN_DUMPABLE";
    /// Windows：系统启用了 WER LocalDumps。
    pub const WER_LOCAL_DUMPS: &str = "WER_LOCAL_DUMPS";

    /// 能靠“把密钥目录及其中文件收紧为仅当前用户可访问”消除的编码，不论级别：Windows 上是 ACL 内容类，Unix 上是
    /// 权限位类（含只警告的 `ACL_DUPLICATE_USER_ACE` 与 `MODE_NOT_EXACT`）。只收紧、绝不放宽。
    ///
    /// 这是唯一的一份清单，两处共用：[`crate::private_dir::ensure_private_dir`] 对已有目录只在检查出其中之一时才收紧
    /// （[`super::Finding::is_repairable`]）；`clairmap init` 的权限修复只在全部 `Error` 级发现都在其中时才动手
    /// （[`super::Finding::is_repairable_error`]、[`super::all_errors_repairable`]）。属主不对、卷不支持 ACL、
    /// 符号链接或联接点、路径不是目录、嵌套过深等问题收紧解决不了，不在其中。
    pub const REPAIRABLE: &[&str] = &[
        ACL_NO_DACL,
        ACL_NOT_PROTECTED,
        ACL_EXTRA_ACE,
        ACL_NO_USER_ACE,
        ACL_NOT_FULL_CONTROL,
        ACL_DUPLICATE_USER_ACE,
        ACL_DIR_NOT_INHERITABLE,
        MODE_TOO_OPEN,
        MODE_NOT_EXACT,
    ];

    /// 全部编码，供契约登记与唯一性测试使用。
    pub const ALL: &[&str] = &[
        ACL_NO_DACL,
        ACL_NOT_PROTECTED,
        ACL_EXTRA_ACE,
        ACL_NO_USER_ACE,
        ACL_NOT_FULL_CONTROL,
        ACL_DUPLICATE_USER_ACE,
        ACL_DIR_NOT_INHERITABLE,
        ACL_OWNER_MISMATCH,
        NO_ACL_SUPPORT,
        IS_REPARSE_POINT,
        MODE_TOO_OPEN,
        MODE_NOT_EXACT,
        MODE_OWNER_MISMATCH,
        MODE_IS_SYMLINK,
        NOT_A_DIRECTORY,
        TOO_DEEP,
        KEY_DIR_SAME_AS_DATA_DIR,
        KEY_DIR_IN_DATA_DIR,
        DATA_DIR_IN_KEY_DIR,
        CLOUD_SYNC_SUSPECTED,
        CLOUD_SYNC_CONFIRMED,
        HARDEN_ERROR_MODE,
        HARDEN_WER_FLAGS,
        HARDEN_FILTER_MISSING,
        HARDEN_RLIMIT_CORE,
        HARDEN_DUMPABLE,
        WER_LOCAL_DUMPS,
    ];
}

/// 严重程度。`Error` 表示保护目标未达成，`Warning` 表示需要人工判断。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Warning,
    Error,
}

impl Severity {
    /// JSON 输出里的写法。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// 一条发现。`code` 是稳定编码，`message` 面向人，`fix` 是修复建议（PLT-011）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub fix: Option<String>,
    /// 发现所指的路径（目录检查与位置分析填写；进程加固类发现为空）。
    pub path: Option<PathBuf>,
}

impl Finding {
    pub fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(code, Severity::Error, message)
    }

    pub fn warning(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(code, Severity::Warning, message)
    }

    fn new(code: &'static str, severity: Severity, message: impl Into<String>) -> Self {
        Self {
            code,
            severity,
            message: message.into(),
            fix: None,
            path: None,
        }
    }

    /// 附修复建议。
    pub fn with_fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }

    /// 附所指路径。
    pub fn with_path(mut self, path: &Path) -> Self {
        self.path = Some(path.to_path_buf());
        self
    }

    /// 是否能靠收紧权限消除，不论级别（见 [`code::REPAIRABLE`]）：`ensure_private_dir` 据此决定已有目录要不要收紧。
    pub fn is_repairable(&self) -> bool {
        code::REPAIRABLE.contains(&self.code)
    }

    /// 是否是 `Error` 级、且能靠收紧权限修复的发现（见 [`code::REPAIRABLE`]）：`clairmap init` 据此决定要不要修复。
    pub fn is_repairable_error(&self) -> bool {
        self.severity == Severity::Error && self.is_repairable()
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {}：{}",
            self.severity.as_str(),
            self.code,
            self.message
        )?;
        if let Some(path) = &self.path {
            write!(f, "（{}）", path.display())?;
        }
        Ok(())
    }
}

/// 是否含 `Error` 级发现。
pub fn has_error(findings: &[Finding]) -> bool {
    findings
        .iter()
        .any(|finding| finding.severity == Severity::Error)
}

/// 全部 `Error` 级发现都能靠收紧权限修复（且至少有一条）：值得尝试 `clairmap init` 的权限修复。
pub fn all_errors_repairable(findings: &[Finding]) -> bool {
    let mut errors = findings
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .peekable();
    errors.peek().is_some() && errors.all(Finding::is_repairable_error)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    // REQ: PLT-011
    #[test]
    fn plt_011_finding_codes_are_unique_screaming_snake_case() {
        let mut seen = HashSet::new();
        for code in code::ALL {
            assert!(seen.insert(*code), "编码重复：{code}");
            assert!(
                code.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                    && !code.starts_with('_')
                    && !code.ends_with('_'),
                "编码格式不符：{code}"
            );
        }
    }

    #[test]
    fn plt_011_finding_builders_carry_fix_and_path() {
        let finding = Finding::warning(code::CLOUD_SYNC_SUSPECTED, "疑似")
            .with_fix("改用本地目录")
            .with_path(Path::new("keys"));
        assert_eq!(finding.severity, Severity::Warning);
        assert_eq!(finding.fix.as_deref(), Some("改用本地目录"));
        assert_eq!(finding.path.as_deref(), Some(Path::new("keys")));
        let text = finding.to_string();
        assert!(
            text.contains("CLOUD_SYNC_SUSPECTED") && text.contains("keys"),
            "{text}"
        );
        assert!(Severity::Error > Severity::Warning);
        assert!(!has_error(&[finding]));
        assert!(has_error(&[Finding::error(code::ACL_NO_DACL, "x")]));
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_only_tightening_fixable_errors_are_repairable() {
        for repairable in code::REPAIRABLE {
            assert!(
                code::ALL.contains(repairable),
                "{repairable} 不在全部编码里"
            );
            assert!(Finding::error(repairable, "x").is_repairable_error());
            assert!(
                !Finding::warning(repairable, "x").is_repairable_error(),
                "Warning 级不需要修复"
            );
        }
        for hopeless in [
            code::NO_ACL_SUPPORT,
            code::MODE_OWNER_MISMATCH,
            code::MODE_IS_SYMLINK,
            code::NOT_A_DIRECTORY,
            code::IS_REPARSE_POINT,
        ] {
            assert!(
                !Finding::error(hopeless, "x").is_repairable_error(),
                "{hopeless}"
            );
        }
        let fixable = Finding::error(code::ACL_EXTRA_ACE, "x");
        let hopeless = Finding::error(code::MODE_OWNER_MISMATCH, "x");
        let warning = Finding::warning(code::TOO_DEEP, "x");
        assert!(all_errors_repairable(&[fixable.clone(), warning.clone()]));
        assert!(
            !all_errors_repairable(&[fixable, hopeless]),
            "混有无法收紧修复的错误时不尝试"
        );
        assert!(!all_errors_repairable(&[warning]), "没有错误就无需修复");
        assert!(!all_errors_repairable(&[]));
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_one_list_decides_both_when_to_tighten_and_when_init_repairs() {
        // 收紧能消除的：Windows 的 ACL 内容类、Unix 的权限位类，不论级别。ensure_private_dir 据此决定已有目录要不要收紧。
        let expected: HashSet<&str> = [
            code::ACL_NO_DACL,
            code::ACL_NOT_PROTECTED,
            code::ACL_EXTRA_ACE,
            code::ACL_NO_USER_ACE,
            code::ACL_NOT_FULL_CONTROL,
            code::ACL_DUPLICATE_USER_ACE,
            code::ACL_DIR_NOT_INHERITABLE,
            code::MODE_TOO_OPEN,
            code::MODE_NOT_EXACT,
        ]
        .into_iter()
        .collect();
        let listed: HashSet<&str> = code::REPAIRABLE.iter().copied().collect();
        assert_eq!(listed, expected);
        assert_eq!(code::REPAIRABLE.len(), expected.len(), "清单里没有重复");
        for repairable in code::REPAIRABLE {
            assert!(
                Finding::warning(repairable, "x").is_repairable(),
                "{repairable}"
            );
            assert!(
                Finding::error(repairable, "x").is_repairable(),
                "{repairable}"
            );
        }
        // 只是警告的两种：收紧时顺带消除，但 clairmap init 不会只为它们动手（修复要求 Error 级）。
        for warning_only in [code::ACL_DUPLICATE_USER_ACE, code::MODE_NOT_EXACT] {
            let finding = Finding::warning(warning_only, "x");
            assert!(finding.is_repairable() && !finding.is_repairable_error());
            assert!(!all_errors_repairable(&[finding]), "{warning_only}");
        }
        // 收紧解决不了的：所有者 / 属主不对、卷不支持 ACL、重解析点与符号链接、不是目录、嵌套过深，以及位置与加固类。
        for hopeless in code::ALL.iter().filter(|code| !expected.contains(*code)) {
            assert!(
                !Finding::warning(hopeless, "x").is_repairable(),
                "{hopeless}"
            );
            assert!(!Finding::error(hopeless, "x").is_repairable(), "{hopeless}");
        }
        for hopeless in [
            code::ACL_OWNER_MISMATCH,
            code::NO_ACL_SUPPORT,
            code::IS_REPARSE_POINT,
            code::MODE_OWNER_MISMATCH,
            code::MODE_IS_SYMLINK,
            code::NOT_A_DIRECTORY,
            code::TOO_DEEP,
        ] {
            assert!(!expected.contains(hopeless), "{hopeless}");
        }
    }
}
