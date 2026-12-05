//! 密钥层级的统一错误类型。
//!
//! `Display` 与 `Debug` 只含路径、错误类别、公开的密钥 ID（SHA-256 前缀，已明文写在文件里）与修复提示；
//! 永远不含密钥、明文、包裹后的密文，也不转述 JSON 解析器的错误文本（它可能引用文件内容，SEC-006、LOG-004）。

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use clairmap_platform::{Finding, PlatformError, Severity, code};

/// 密钥层级操作的错误。
#[derive(Debug)]
pub(crate) enum KeyError {
    /// 文件或目录不存在。
    NotFound {
        path: PathBuf,
        /// 是什么（“主密钥文件”“密钥目录”等）。
        what: &'static str,
        /// 修复提示（可含真实路径）。
        hint: String,
    },
    /// 目标已存在，拒绝覆盖（覆盖密钥文件会让现有数据永久无法解密）。
    AlreadyExists { path: PathBuf, what: &'static str },
    /// 格式错误：不是合法的 JSON、字段缺失或取值不合法、长度不符、内部不一致。
    Format { path: PathBuf, reason: &'static str },
    /// 目录或文件的访问权限不符合要求（ADR-0026：只有 Error 级发现才拒绝）。
    Permission {
        path: PathBuf,
        /// 发现项的稳定编码（见 `clairmap_platform::code`）。
        codes: Vec<&'static str>,
        /// 第一条发现附带的修复建议。
        fix: Option<String>,
    },
    /// 完整性检查失败：密钥不对、被篡改、被挪作他用或被截断，不区分原因。
    /// `path` 在能确定出错文件时由调用方补上（[`KeyError::at`]）。
    Integrity { path: Option<PathBuf> },
    /// 不支持的文件版本、算法套件、保护方式或数据库主版本。
    Unsupported {
        path: PathBuf,
        what: &'static str,
        /// 经过净化的取值：只会是数字或本程序认识的名字，绝不是文件里的任意文本。
        value: String,
    },
    /// 项目密钥文件由另一把主密钥包裹（密钥 ID 是公开的 SHA-256 前缀，不是秘密）。
    WrongMasterKey {
        path: PathBuf,
        file_key_id: String,
        current_key_id: String,
    },
    /// 项目密钥文件记录的项目与要打开的项目不一致。
    ProjectMismatch { path: PathBuf },
    /// 要初始化为密钥目录的目录里已有其他文件：收紧权限会改动它们，所以拒绝。
    DirNotEmpty { path: PathBuf },
    /// 已有 `master.key` 的密钥目录权限不对，但目录里还有本程序不认识的条目：自动收紧会改动它们的权限，所以不动手。
    UnrelatedFiles { path: PathBuf, entry: String },
    /// 密钥目录里有主密钥导入的待补记标记（`key-import.pending`），却没有 `master.key`：上次 `key import` 在发布主密钥之前中断了。
    /// 新建主密钥会让那次导入永远对不上，所以拒绝（SEC-014）。`path` 是标记文件。
    ImportPending { path: PathBuf },
    /// 读写文件失败。
    Io { path: PathBuf, source: io::Error },
    /// 系统随机数不可用。
    Random,
}

impl KeyError {
    pub(crate) fn not_found(path: &Path, what: &'static str, hint: impl Into<String>) -> Self {
        Self::NotFound {
            path: path.to_path_buf(),
            what,
            hint: hint.into(),
        }
    }

    pub(crate) fn already_exists(path: &Path, what: &'static str) -> Self {
        Self::AlreadyExists {
            path: path.to_path_buf(),
            what,
        }
    }

    pub(crate) fn format(path: &Path, reason: &'static str) -> Self {
        Self::Format {
            path: path.to_path_buf(),
            reason,
        }
    }

    pub(crate) fn unsupported(path: &Path, what: &'static str, value: impl Into<String>) -> Self {
        Self::Unsupported {
            path: path.to_path_buf(),
            what,
            value: value.into(),
        }
    }

    pub(crate) fn unrelated_files(path: &Path, entry: &OsStr) -> Self {
        Self::UnrelatedFiles {
            path: path.to_path_buf(),
            entry: entry.to_string_lossy().into_owned(),
        }
    }

    pub(crate) fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    /// 无出处的完整性错误（包裹层使用）。
    pub(crate) fn integrity() -> Self {
        Self::Integrity { path: None }
    }

    /// 完整性错误补上出错的文件；其他错误原样返回。
    pub(crate) fn at(self, path: &Path) -> Self {
        match self {
            Self::Integrity { path: None } => Self::Integrity {
                path: Some(path.to_path_buf()),
            },
            other => other,
        }
    }

    /// 由平台层的目录检查发现项构造权限错误：只收 Error 级发现的编码，附第一条的修复建议。
    pub(crate) fn permission(path: &Path, findings: &[Finding]) -> Self {
        let errors: Vec<&Finding> = findings
            .iter()
            .filter(|finding| finding.severity == Severity::Error)
            .collect();
        Self::Permission {
            path: path.to_path_buf(),
            codes: errors.iter().map(|finding| finding.code).collect(),
            fix: errors.iter().find_map(|finding| finding.fix.clone()),
        }
    }

    /// 平台层错误转换：I/O 与权限类各归其类。
    pub(crate) fn from_platform(path: &Path, error: PlatformError) -> Self {
        match error {
            PlatformError::Io(source) => Self::io(path, source),
            PlatformError::NotADirectory(_) => Self::Permission {
                path: path.to_path_buf(),
                codes: vec![code::NOT_A_DIRECTORY],
                fix: Some("删除或改名该路径后重新初始化密钥目录".to_string()),
            },
            PlatformError::SymlinkRefused(_) => Self::Permission {
                path: path.to_path_buf(),
                codes: vec![code::IS_REPARSE_POINT],
                fix: Some("改用真实目录，不要让密钥目录是符号链接或联接点".to_string()),
            },
            PlatformError::VerificationFailed { findings, .. } => Self::permission(path, &findings),
        }
    }
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { path, what, hint } => {
                write!(f, "{} 不存在（{what}）。{hint}", path.display())
            }
            Self::AlreadyExists { path, what } => write!(
                f,
                "{} 已存在（{what}），拒绝覆盖。覆盖密钥文件会让现有数据永久无法解密；确需重建时，请先备份并手动移走该文件",
                path.display()
            ),
            Self::Format { path, reason } => write!(
                f,
                "{} 格式错误：{reason}。文件可能已损坏，请从备份恢复",
                path.display()
            ),
            Self::Permission { path, codes, fix } => {
                write!(
                    f,
                    "{} 的访问权限不符合要求（{}）。",
                    path.display(),
                    codes.join("、")
                )?;
                match fix {
                    Some(fix) => f.write_str(fix),
                    None => f.write_str("运行 doctor 查看详情并按建议修复"),
                }
            }
            Self::Integrity { path: Some(path) } => write!(
                f,
                "{} 完整性检查失败：密钥不对、文件被篡改或被挪作他用。请确认使用的主密钥与目录正确，或从备份恢复",
                path.display()
            ),
            Self::Integrity { path: None } => f.write_str(
                "密钥完整性检查失败：密钥不对、数据被篡改或被挪作他用。请确认使用的主密钥正确，或从备份恢复",
            ),
            Self::Unsupported { path, what, value } => write!(
                f,
                "{} 使用了不支持的{what}（{value}）。请升级到支持它的版本，或改用受支持的取值",
                path.display()
            ),
            Self::WrongMasterKey {
                path,
                file_key_id,
                current_key_id,
            } => write!(
                f,
                "{}：该项目由另一个主密钥加密（文件记录的主密钥 ID 为 {file_key_id}，当前主密钥 ID 为 {current_key_id}）。请使用该项目所属的密钥目录，或把对应的主密钥备份（master.key）放回密钥目录",
                path.display()
            ),
            Self::ProjectMismatch { path } => write!(
                f,
                "{} 记录的项目与要打开的项目不一致。项目密钥文件可能被复制到了别的项目目录，请把它放回原项目",
                path.display()
            ),
            Self::DirNotEmpty { path } => write!(
                f,
                "{} 不是空目录，且其中没有主密钥文件。初始化密钥目录会收紧目录及其中文件的访问权限，为避免改动无关文件，请改用一个新建的空目录（--key-dir 或 CLAIRMAP_KEY_DIR）",
                path.display()
            ),
            Self::UnrelatedFiles { path, entry } => write!(
                f,
                "{} 的访问权限不符合要求，但目录里有本程序不认识的条目（{entry}）。收紧权限会改动目录里全部文件，为避免改动无关文件，clairmap init 不会自动修复。请把 master.key 放进一个专用的目录（--key-dir 或 CLAIRMAP_KEY_DIR 指向它），或运行 clairmap doctor 查看手动修复命令，确认整个目录都可以收紧后自行执行",
                path.display()
            ),
            Self::ImportPending { path } => write!(
                f,
                "{} 是一次主密钥导入的待补记标记，而密钥目录里没有 master.key：上次 clairmap key import 很可能在安装主密钥之前中断了，\
                 因此不会新建主密钥。重新运行 clairmap key import 导入同一个文件即可完成；确认放弃那次导入时，先移走这个标记文件",
                path.display()
            ),
            Self::Io { path, source } => {
                write!(f, "{} 读写失败：{source}", path.display())
            }
            Self::Random => f.write_str("系统随机数不可用，无法生成密钥。请检查操作系统的随机数服务"),
        }
    }
}

impl std::error::Error for KeyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 平台层的错误各归其类；读回验证不通过只收 `Error` 级发现的编码，附第一条的修复建议。
    /// 不能限制访问的位置不再是错误（ADR-0033 的补充，2026-12-02），平台层也就没有对应的错误可转。
    // REQ: SEC-002
    #[test]
    fn sec_002_platform_errors_map_to_their_key_error_categories() {
        let path = Path::new("keys");
        let error = KeyError::from_platform(
            path,
            PlatformError::VerificationFailed {
                path: path.to_path_buf(),
                findings: vec![
                    Finding::warning(code::TOO_DEEP, "w"),
                    Finding::error(code::MODE_TOO_OPEN, "e").with_fix("chmod"),
                ],
            },
        );
        match &error {
            KeyError::Permission { codes, fix, .. } => {
                assert_eq!(codes, &[code::MODE_TOO_OPEN]);
                assert_eq!(fix.as_deref(), Some("chmod"));
            }
            other => panic!("应是权限错误：{other:?}"),
        }
        assert!(matches!(
            KeyError::from_platform(path, PlatformError::SymlinkRefused(path.to_path_buf())),
            KeyError::Permission { ref codes, .. } if codes == &[code::IS_REPARSE_POINT]
        ));
        assert!(matches!(
            KeyError::from_platform(path, PlatformError::NotADirectory(path.to_path_buf())),
            KeyError::Permission { ref codes, .. } if codes == &[code::NOT_A_DIRECTORY]
        ));
        assert!(matches!(
            KeyError::from_platform(path, std::io::Error::other("x").into()),
            KeyError::Io { .. }
        ));
    }
}
