//! 平台接口的错误类型。
//!
//! 错误信息只含路径与系统错误，不含文件内容、密钥或凭据（SEC-006、LOG-004）。

use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::finding::Finding;

/// 本 crate 的结果类型。
pub type Result<T> = std::result::Result<T, PlatformError>;

/// 平台接口的错误。
#[derive(Debug)]
pub enum PlatformError {
    /// 底层 I/O 或系统调用失败（含 `AlreadyExists`、`NotFound`、`PermissionDenied` 等）。
    Io(io::Error),
    /// 目标已存在但不是目录。
    NotADirectory(PathBuf),
    /// 目标是符号链接或联接点：设置权限会落到链接指向的别处，一律拒绝。
    SymlinkRefused(PathBuf),
    /// 能限制访问的文件系统上，权限设置之后读回验证未通过：保护目标没有达成。
    /// （不能限制访问的文件系统上不报错：照常建出并把判定交给调用方，见 [`crate::volume::AccessControl`]。）
    VerificationFailed {
        path: PathBuf,
        findings: Vec<Finding>,
    },
}

impl PlatformError {
    /// 若是 I/O 错误，返回其种类。
    pub fn io_kind(&self) -> Option<io::ErrorKind> {
        match self {
            Self::Io(error) => Some(error.kind()),
            _ => None,
        }
    }

    /// 目标已存在（创建时的 `AlreadyExists`）。
    pub fn is_already_exists(&self) -> bool {
        self.io_kind() == Some(io::ErrorKind::AlreadyExists)
    }
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "系统调用失败：{error}"),
            Self::NotADirectory(path) => write!(f, "{} 已存在且不是目录", path.display()),
            Self::SymlinkRefused(path) => {
                write!(f, "{} 是符号链接或联接点，拒绝对其设置权限", path.display())
            }
            Self::VerificationFailed { path, findings } => {
                let codes: Vec<&str> = findings.iter().map(|finding| finding.code).collect();
                write!(
                    f,
                    "{} 权限设置后读回验证未通过：{}",
                    path.display(),
                    codes.join("、")
                )
            }
        }
    }
}

impl std::error::Error for PlatformError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for PlatformError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: SEC-002
    #[test]
    fn sec_002_error_display_names_path_and_codes_only() {
        let error = PlatformError::VerificationFailed {
            path: PathBuf::from("keys"),
            findings: vec![Finding::error("ACL_EXTRA_ACE", "含其他账户的授权")],
        };
        let text = error.to_string();
        assert!(
            text.contains("keys") && text.contains("ACL_EXTRA_ACE"),
            "{text}"
        );
        assert!(
            !text.contains("授权"),
            "错误信息只列编码，不展开细节：{text}"
        );
    }

    #[test]
    fn sec_002_already_exists_is_recognized_through_the_wrapper() {
        let error = PlatformError::from(io::Error::from(io::ErrorKind::AlreadyExists));
        assert!(error.is_already_exists());
        assert!(!PlatformError::NotADirectory(PathBuf::from("x")).is_already_exists());
        assert!(std::error::Error::source(&error).is_some());
    }
}
