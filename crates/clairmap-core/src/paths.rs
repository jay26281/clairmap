//! 数据目录与密钥目录的解析（PLT-007，见 docs/specs/crypto.md 第 4、5 节）。
//!
//! - 数据目录：Windows `%LOCALAPPDATA%\clairmap`，Linux `~/.local/share/clairmap`，macOS `~/Library/Application Support/clairmap`。
//! - 密钥目录：用户主目录下的 `.clairmap`（Windows 为 `%USERPROFILE%\.clairmap`），与数据目录分离。
//! - 覆盖方式：命令参数 `--key-dir` / `--data-dir`，或环境变量 `CLAIRMAP_KEY_DIR` / `CLAIRMAP_DATA_DIR`；
//!   优先级为命令参数 > 环境变量 > 默认位置（配置文件一层随配置分层 ARC-013 接入，见 open_issues）。
//!
//! 解析是纯函数：环境变量与操作系统以参数传入，所有平台的默认位置都能在任一平台上测试。
//! 本模块不访问文件系统（不创建、不检查目录），只是算出位置；权限与重合检查在 `doctor`。

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use clairmap_contracts::system::PathSource;

use crate::product;

/// 密钥目录中的主密钥文件名（crypto.md 第 4 节）。
pub const MASTER_KEY_FILE: &str = "master.key";

/// 覆盖密钥目录的环境变量，等于 `ENV_PREFIX` 加 `KEY_DIR`。
pub const KEY_DIR_ENV: &str = "CLAIRMAP_KEY_DIR";

/// 覆盖数据目录的环境变量，等于 `ENV_PREFIX` 加 `DATA_DIR`。
pub const DATA_DIR_ENV: &str = "CLAIRMAP_DATA_DIR";

/// 操作系统，决定数据目录的默认位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Linux,
    MacOs,
}

impl Os {
    /// 当前编译目标。clairmap-platform 只支持 Windows 与 Unix 系，其余 Unix 按 Linux 处理。
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }

    /// 主目录所在的环境变量。
    fn home_variable(self) -> &'static str {
        match self {
            Self::Windows => "USERPROFILE",
            Self::Linux | Self::MacOs => "HOME",
        }
    }
}

/// 来自命令行的覆盖。`None` 表示没有指定，继续看环境变量与默认位置。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathOverrides {
    /// `--key-dir`。
    pub key_dir: Option<PathBuf>,
    /// `--data-dir`。
    pub data_dir: Option<PathBuf>,
}

impl PathOverrides {
    /// 由全局选项的取值构造。`lookup` 按 `commands::GLOBAL_OPTIONS` 中的名称（`key_dir`、`data_dir`）取值，
    /// 各适配层（CLI 的 `--key-dir`、MCP 与本地 API 的启动参数）用同一个入口，避免各自解释一遍。
    pub fn from_options(lookup: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            key_dir: lookup("key_dir").map(PathBuf::from),
            data_dir: lookup("data_dir").map(PathBuf::from),
        }
    }
}

/// 解析出的一个目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDir {
    /// 绝对路径；目录不一定存在。
    pub path: PathBuf,
    /// 位置的来源。
    pub source: PathSource,
}

/// 解析出的两个目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locations {
    /// 密钥目录。
    pub key_dir: ResolvedDir,
    /// 数据目录。
    pub data_dir: ResolvedDir,
}

impl Locations {
    /// 主密钥文件的路径。
    pub fn master_key_path(&self) -> PathBuf {
        self.key_dir.path.join(MASTER_KEY_FILE)
    }
}

/// 位置解析失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    /// 命令参数给了空路径。
    Empty {
        /// 出错的参数，如 `--key-dir`。
        option: &'static str,
    },
    /// 需要默认位置，但环境里没有用户主目录。
    HomeUnknown {
        /// 缺失的环境变量名。
        variable: &'static str,
        /// 可以用来显式指定的参数。
        option: &'static str,
        /// 可以用来显式指定的环境变量。
        env: &'static str,
    },
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty { option } => write!(f, "{option} 不能是空路径"),
            Self::HomeUnknown {
                variable,
                option,
                env,
            } => write!(
                f,
                "无法确定默认位置：环境变量 {variable} 未设置。请用 {option} 或环境变量 {env} 显式指定"
            ),
        }
    }
}

impl std::error::Error for PathError {}

/// 按命令参数、环境变量、默认位置的优先级解析两个目录。
///
/// `env` 读环境变量，`os` 决定默认位置。空字符串的环境变量按未设置处理。
pub fn resolve(
    overrides: &PathOverrides,
    env: &dyn Fn(&str) -> Option<OsString>,
    os: Os,
) -> Result<Locations, PathError> {
    Ok(Locations {
        key_dir: resolve_dir(
            overrides.key_dir.as_deref(),
            "--key-dir",
            KEY_DIR_ENV,
            env,
            || default_key_dir(env, os),
        )?,
        data_dir: resolve_dir(
            overrides.data_dir.as_deref(),
            "--data-dir",
            DATA_DIR_ENV,
            env,
            || default_data_dir(env, os),
        )?,
    })
}

/// 用真实的环境变量与当前操作系统解析。
pub fn resolve_system(overrides: &PathOverrides) -> Result<Locations, PathError> {
    resolve(overrides, &|name| std::env::var_os(name), Os::current())
}

fn resolve_dir(
    argument: Option<&Path>,
    option: &'static str,
    env_name: &'static str,
    env: &dyn Fn(&str) -> Option<OsString>,
    default: impl FnOnce() -> Result<PathBuf, PathError>,
) -> Result<ResolvedDir, PathError> {
    if let Some(path) = argument {
        if path.as_os_str().is_empty() {
            return Err(PathError::Empty { option });
        }
        return Ok(ResolvedDir {
            path: absolute(path),
            source: PathSource::Argument,
        });
    }
    if let Some(value) = non_empty(env(env_name)) {
        return Ok(ResolvedDir {
            path: absolute(Path::new(&value)),
            source: PathSource::Environment,
        });
    }
    Ok(ResolvedDir {
        path: default()?,
        source: PathSource::Default,
    })
}

/// 相对路径按当前工作目录转为绝对路径，使后续工作目录变化不影响位置；失败时保持原样。
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn non_empty(value: Option<OsString>) -> Option<OsString> {
    value.filter(|value| !value.is_empty())
}

fn home_dir(
    env: &dyn Fn(&str) -> Option<OsString>,
    os: Os,
    option: &'static str,
    env_name: &'static str,
) -> Result<PathBuf, PathError> {
    non_empty(env(os.home_variable()))
        .map(PathBuf::from)
        .ok_or(PathError::HomeUnknown {
            variable: os.home_variable(),
            option,
            env: env_name,
        })
}

fn default_key_dir(env: &dyn Fn(&str) -> Option<OsString>, os: Os) -> Result<PathBuf, PathError> {
    Ok(home_dir(env, os, "--key-dir", KEY_DIR_ENV)?.join(product::KEY_DIR_NAME))
}

fn default_data_dir(env: &dyn Fn(&str) -> Option<OsString>, os: Os) -> Result<PathBuf, PathError> {
    match os {
        Os::Windows => {
            // `%LOCALAPPDATA%` 缺失（极少见）时退回用户目录下的 AppData\Local。
            if let Some(local) = non_empty(env("LOCALAPPDATA")) {
                return Ok(PathBuf::from(local).join(product::DATA_DIR_NAME));
            }
            Ok(home_dir(env, os, "--data-dir", DATA_DIR_ENV)?
                .join("AppData")
                .join("Local")
                .join(product::DATA_DIR_NAME))
        }
        Os::Linux => Ok(home_dir(env, os, "--data-dir", DATA_DIR_ENV)?
            .join(".local")
            .join("share")
            .join(product::DATA_DIR_NAME)),
        Os::MacOs => Ok(home_dir(env, os, "--data-dir", DATA_DIR_ENV)?
            .join("Library")
            .join("Application Support")
            .join(product::DATA_DIR_NAME)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 假环境：只含给定的变量。
    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    fn resolved(os: Os, pairs: &[(&str, &str)], overrides: &PathOverrides) -> Locations {
        resolve(overrides, &env_of(pairs), os).expect("解析成功")
    }

    #[test]
    fn plt_007_env_constants_match_the_product_prefix() {
        assert_eq!(KEY_DIR_ENV, format!("{}KEY_DIR", product::ENV_PREFIX));
        assert_eq!(DATA_DIR_ENV, format!("{}DATA_DIR", product::ENV_PREFIX));
    }

    #[test]
    fn plt_007_global_options_map_to_overrides() {
        let overrides = PathOverrides::from_options(&|name| Some(format!("/opt/{name}")));
        assert_eq!(overrides.key_dir, Some(PathBuf::from("/opt/key_dir")));
        assert_eq!(overrides.data_dir, Some(PathBuf::from("/opt/data_dir")));
        assert_eq!(
            PathOverrides::from_options(&|_| None),
            PathOverrides::default()
        );
        // 登记的全局选项里，带值的（目录）与这里认识的名称一致；开关（`--quiet`）由适配层自己处理，不是目录覆盖。
        let names: Vec<&str> = crate::commands::GLOBAL_OPTIONS
            .iter()
            .filter(|option| option.kind == crate::commands::ArgKind::Option)
            .map(|option| option.name)
            .collect();
        assert_eq!(names, ["key_dir", "data_dir"]);
    }

    #[test]
    fn plt_007_windows_defaults() {
        let locations = resolved(
            Os::Windows,
            &[
                ("USERPROFILE", r"C:\Users\lin"),
                ("LOCALAPPDATA", r"C:\Users\lin\AppData\Local"),
            ],
            &PathOverrides::default(),
        );
        assert_eq!(
            locations.key_dir.path,
            PathBuf::from(r"C:\Users\lin").join(".clairmap")
        );
        assert_eq!(
            locations.data_dir.path,
            PathBuf::from(r"C:\Users\lin\AppData\Local").join("clairmap")
        );
        assert_eq!(locations.key_dir.source, PathSource::Default);
        assert_eq!(locations.data_dir.source, PathSource::Default);
        assert_eq!(
            locations.master_key_path(),
            locations.key_dir.path.join("master.key")
        );
    }

    #[test]
    fn plt_007_windows_data_dir_falls_back_without_localappdata() {
        let locations = resolved(
            Os::Windows,
            &[("USERPROFILE", r"C:\Users\lin")],
            &PathOverrides::default(),
        );
        assert_eq!(
            locations.data_dir.path,
            PathBuf::from(r"C:\Users\lin")
                .join("AppData")
                .join("Local")
                .join("clairmap")
        );
    }

    #[test]
    fn plt_007_linux_defaults() {
        let locations = resolved(
            Os::Linux,
            &[("HOME", "/home/lin")],
            &PathOverrides::default(),
        );
        assert_eq!(
            locations.key_dir.path,
            PathBuf::from("/home/lin").join(".clairmap")
        );
        assert_eq!(
            locations.data_dir.path,
            PathBuf::from("/home/lin")
                .join(".local")
                .join("share")
                .join("clairmap")
        );
    }

    #[test]
    fn plt_007_macos_defaults() {
        let locations = resolved(
            Os::MacOs,
            &[("HOME", "/Users/lin")],
            &PathOverrides::default(),
        );
        assert_eq!(
            locations.key_dir.path,
            PathBuf::from("/Users/lin").join(".clairmap")
        );
        assert_eq!(
            locations.data_dir.path,
            PathBuf::from("/Users/lin")
                .join("Library")
                .join("Application Support")
                .join("clairmap")
        );
    }

    #[test]
    fn plt_007_key_and_data_dirs_are_separate_by_default() {
        for (os, pairs) in [
            (
                Os::Windows,
                vec![
                    ("USERPROFILE", r"C:\Users\lin"),
                    ("LOCALAPPDATA", r"C:\Users\lin\AppData\Local"),
                ],
            ),
            (Os::Linux, vec![("HOME", "/home/lin")]),
            (Os::MacOs, vec![("HOME", "/Users/lin")]),
        ] {
            let locations = resolved(os, &pairs, &PathOverrides::default());
            assert_ne!(locations.key_dir.path, locations.data_dir.path, "{os:?}");
            assert!(
                !locations.key_dir.path.starts_with(&locations.data_dir.path)
                    && !locations.data_dir.path.starts_with(&locations.key_dir.path),
                "{os:?} 的默认密钥目录与数据目录不应互相包含"
            );
        }
    }

    #[test]
    fn plt_007_environment_overrides_defaults() {
        let locations = resolved(
            Os::Linux,
            &[
                ("HOME", "/home/lin"),
                ("CLAIRMAP_KEY_DIR", "/media/usb/keys"),
                ("CLAIRMAP_DATA_DIR", "/srv/clairmap"),
            ],
            &PathOverrides::default(),
        );
        assert_eq!(
            locations.key_dir.path,
            absolute(Path::new("/media/usb/keys"))
        );
        assert_eq!(locations.key_dir.source, PathSource::Environment);
        assert_eq!(
            locations.data_dir.path,
            absolute(Path::new("/srv/clairmap"))
        );
        assert_eq!(locations.data_dir.source, PathSource::Environment);
    }

    #[test]
    fn plt_007_argument_overrides_environment() {
        let locations = resolved(
            Os::Linux,
            &[
                ("HOME", "/home/lin"),
                ("CLAIRMAP_KEY_DIR", "/from/env"),
                ("CLAIRMAP_DATA_DIR", "/from/env-data"),
            ],
            &PathOverrides {
                key_dir: Some(PathBuf::from("/from/arg")),
                data_dir: Some(PathBuf::from("/from/arg-data")),
            },
        );
        assert_eq!(locations.key_dir.path, absolute(Path::new("/from/arg")));
        assert_eq!(locations.key_dir.source, PathSource::Argument);
        assert_eq!(
            locations.data_dir.path,
            absolute(Path::new("/from/arg-data"))
        );
        assert_eq!(locations.data_dir.source, PathSource::Argument);
    }

    #[test]
    fn plt_007_empty_environment_variable_counts_as_unset() {
        let locations = resolved(
            Os::Linux,
            &[("HOME", "/home/lin"), ("CLAIRMAP_KEY_DIR", "")],
            &PathOverrides::default(),
        );
        assert_eq!(locations.key_dir.source, PathSource::Default);
    }

    #[test]
    fn plt_007_relative_overrides_become_absolute() {
        let locations = resolved(
            Os::Linux,
            &[("HOME", "/home/lin")],
            &PathOverrides {
                key_dir: Some(PathBuf::from("keys")),
                data_dir: None,
            },
        );
        assert!(locations.key_dir.path.is_absolute());
        assert!(locations.key_dir.path.ends_with("keys"));
    }

    #[test]
    fn plt_007_empty_argument_is_rejected_and_names_the_option() {
        let error = resolve(
            &PathOverrides {
                key_dir: Some(PathBuf::new()),
                data_dir: None,
            },
            &env_of(&[("HOME", "/home/lin")]),
            Os::Linux,
        )
        .expect_err("空路径无效");
        assert_eq!(
            error,
            PathError::Empty {
                option: "--key-dir"
            }
        );
        assert!(error.to_string().contains("--key-dir"));
    }

    #[test]
    fn plt_007_missing_home_is_reported_only_when_a_default_is_needed() {
        let error =
            resolve(&PathOverrides::default(), &env_of(&[]), Os::Linux).expect_err("没有主目录");
        let text = error.to_string();
        assert!(
            text.contains("HOME")
                && text.contains("--key-dir")
                && text.contains("CLAIRMAP_KEY_DIR"),
            "{text}"
        );
        // 两个目录都显式指定时，不需要主目录。
        let locations = resolve(
            &PathOverrides {
                key_dir: Some(PathBuf::from("/k")),
                data_dir: Some(PathBuf::from("/d")),
            },
            &env_of(&[]),
            Os::Linux,
        )
        .expect("无需主目录");
        assert_eq!(locations.key_dir.path, absolute(Path::new("/k")));
    }
}
