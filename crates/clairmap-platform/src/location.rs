//! 位置分析：密钥目录与数据目录重合、位于云同步目录（PLT-007、PLT-011）。
//!
//! 云同步识别由三层叠加，命中任一层即警告，同一提供方合并为一条：
//! 1. 环境变量：Windows 的 `OneDrive`、`OneDriveConsumer`、`OneDriveCommercial`；
//! 2. 目录名启发式：OneDrive / Dropbox / iCloud / Google Drive / 坚果云 / 百度网盘 等常见同步根的名字；
//! 3. Windows 云文件 API `CfGetSyncRootInfoByPath`：任何注册为同步根的目录（含用户把 OneDrive 改到别处）。
//!
//! 环境变量在 OneDrive 从未登录时也存在，所以只命中前两层是“疑似”（`CLOUD_SYNC_SUSPECTED`），
//! 命中云文件 API 才是“已确认”（`CLOUD_SYNC_CONFIRMED`）。
//!
//! 环境与云文件查询都以参数注入（[`Probes`]），便于在没有 OneDrive 的 CI 上做确定性测试；
//! 生产代码调用 [`analyze_system_locations`]。

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::finding::{Finding, code};

/// 路径之间的包含关系。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlap {
    /// 同一个目录。
    Same,
    /// 第一个在第二个之内。
    FirstInsideSecond,
    /// 第二个在第一个之内。
    SecondInsideFirst,
}

/// 环境探针：读环境变量、问系统云文件 API。
pub struct Probes<'a> {
    /// 读环境变量。
    pub env: &'a dyn Fn(&str) -> Option<OsString>,
    /// 云文件 API：返回路径所属同步根的提供方名称。传入的路径可以尚不存在。
    pub cloud_api: &'a dyn Fn(&Path) -> Option<String>,
}

/// 词法上去掉 `.` 与 `..` 段（`a/b/../c` 变成 `a/c`）。Unix 的 `absolute` 不处理它们，
/// 而含 `..` 的路径在中间目录不存在时无法 canonicalize，不处理会让重合判断被 `..` 绕过。
fn remove_dot_segments(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // 已经在根上时 `..` 仍是根；相对路径开头的 `..` 无法消去，保留。
                match out.components().next_back() {
                    Some(Component::Normal(_)) => {
                        out.pop();
                    }
                    Some(Component::RootDir | Component::Prefix(_)) => {}
                    _ => out.push(component.as_os_str()),
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 把路径规范化到可比较的形式：绝对化、去掉 `.` 与 `..` 段、解析已存在部分的符号链接与 8.3 短名、
/// 去掉 Windows 的 `\\?\` 前缀。路径不必存在（`doctor` 要能检查尚未创建的默认目录）。
pub fn normalize(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let absolute = remove_dot_segments(&absolute);
    // 找最近的已存在祖先做 canonicalize，其余部分按字面拼回。
    let mut existing = absolute.as_path();
    let mut rest: Vec<&OsStr> = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            let mut out = strip_verbatim(real);
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name);
                existing = parent;
            }
            _ => return absolute,
        }
    }
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest.to_string())
    } else {
        path
    }
}

/// 本平台的文件系统默认是否不区分大小写。
fn default_case_insensitive() -> bool {
    cfg!(any(windows, target_os = "macos"))
}

/// 规范化后逐组件比较用的形式；不区分大小写时统一转小写。
fn folded_components(path: &Path, case_insensitive: bool) -> Vec<String> {
    path.components()
        .map(|component| {
            let text = component.as_os_str().to_string_lossy();
            if case_insensitive {
                text.to_lowercase()
            } else {
                text.into_owned()
            }
        })
        .collect()
}

fn overlap_of(first: &[String], second: &[String]) -> Option<Overlap> {
    if first == second {
        Some(Overlap::Same)
    } else if first.starts_with(second) {
        Some(Overlap::FirstInsideSecond)
    } else if second.starts_with(first) {
        Some(Overlap::SecondInsideFirst)
    } else {
        None
    }
}

/// 判断两个路径是否相同或互相包含（按路径组件比较，不会把 `C:\ab` 当成 `C:\a` 的子目录；
/// Windows 与 macOS 不区分大小写）。
pub fn overlap(first: &Path, second: &Path) -> Option<Overlap> {
    overlap_with_case(first, second, default_case_insensitive())
}

fn overlap_with_case(first: &Path, second: &Path, case_insensitive: bool) -> Option<Overlap> {
    overlap_of(
        &folded_components(&normalize(first), case_insensitive),
        &folded_components(&normalize(second), case_insensitive),
    )
}

/// 识别云同步的层次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// 环境变量指向的同步根。
    Env,
    /// 目录名启发式。
    Name,
    /// 系统云文件 API。
    Api,
}

/// 一次云同步命中。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudHit {
    /// 面向人的提供方名称。
    pub provider: String,
    /// 合并用的提供方族：同一族的多层命中合并为一条发现。
    pub family: String,
    pub layer: Layer,
    /// 命中依据。
    pub evidence: String,
}

/// 把提供方名称归到族（云文件 API 返回的名称与启发式的名称写法不同，如 `OneDrive` 与 `OneDrive（个人）`）。
fn family_of(provider: &str) -> String {
    let lower = provider.trim().to_lowercase();
    for (needle, family) in [
        ("onedrive", "onedrive"),
        ("dropbox", "dropbox"),
        ("google", "google drive"),
        ("icloud", "icloud drive"),
        ("nextcloud", "nextcloud / owncloud"),
        ("owncloud", "nextcloud / owncloud"),
    ] {
        if lower.contains(needle) {
            return family.to_string();
        }
    }
    lower
}

/// 环境变量里声明的云同步根：`(显示名, 目录, 变量名)`。
pub fn cloud_roots_from_env(
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Vec<(String, PathBuf, &'static str)> {
    // Windows 的 OneDrive 客户端设置这三个变量；个人版与商业版并存时后两者分别指向各自目录。
    const VARS: [(&str, &str); 3] = [
        ("OneDrive", "OneDrive"),
        ("OneDriveConsumer", "OneDrive（个人）"),
        ("OneDriveCommercial", "OneDrive（商业）"),
    ];
    VARS.iter()
        .filter_map(|(variable, label)| {
            let value = env(variable)?;
            if value.is_empty() {
                return None;
            }
            Some((label.to_string(), PathBuf::from(value), *variable))
        })
        .collect()
}

/// 目录名启发式：路径上任一组件的名字像云同步根；返回提供方显示名。
pub fn cloud_name_hit(path: &Path) -> Option<String> {
    let parts: Vec<String> = path
        .components()
        .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    for (index, name) in parts.iter().enumerate() {
        let parent = index.checked_sub(1).map(|i| parts[i].as_str());
        let hit: Option<&str> = if name == "onedrive"
            || name.starts_with("onedrive - ")
            || name.starts_with("onedrive-")
        {
            Some("OneDrive")
        } else if name == "dropbox" || name.starts_with("dropbox (") {
            Some("Dropbox")
        } else if name == "google drive" || name == "googledrive" || name == "my drive" {
            Some("Google Drive")
        } else if name == "icloud drive" || name == "iclouddrive" || name == "icloud" {
            Some("iCloud Drive")
        } else if name == "mobile documents" && parent == Some("library") {
            Some("iCloud Drive（macOS）")
        } else if name == "cloudstorage" && parent == Some("library") {
            Some("File Provider 云盘（macOS ~/Library/CloudStorage）")
        } else if name == "box" || name == "box sync" {
            Some("Box")
        } else if name.starts_with("nextcloud") || name.starts_with("owncloud") {
            Some("Nextcloud / ownCloud")
        } else if name.starts_with("pcloud")
            || name == "megasync"
            || name == "mega"
            || name.starts_with("seafile")
        {
            Some("pCloud / MEGA / Seafile")
        } else if name.starts_with("坚果云") || name.starts_with("nutstore") {
            Some("坚果云")
        } else if name.starts_with("百度网盘")
            || name.starts_with("baidunetdisk")
            || name.starts_with("baidusyncdisk")
        {
            Some("百度网盘")
        } else if name.starts_with("阿里云盘")
            || name.starts_with("aliyundrive")
            || name.starts_with("alipan")
        {
            Some("阿里云盘")
        } else if name.starts_with("微云") || name.starts_with("weiyun") {
            Some("腾讯微云")
        } else {
            None
        };
        if let Some(provider) = hit {
            return Some(provider.to_string());
        }
    }
    None
}

/// 综合三层识别，返回全部命中（未合并）。
pub fn cloud_hits(path: &Path, probes: &Probes<'_>) -> Vec<CloudHit> {
    let normalized = normalize(path);
    let case_insensitive = default_case_insensitive();
    let components = folded_components(&normalized, case_insensitive);
    let mut hits = Vec::new();
    for (label, root, variable) in cloud_roots_from_env(probes.env) {
        let root_components = folded_components(&normalize(&root), case_insensitive);
        if components.starts_with(&root_components) {
            hits.push(CloudHit {
                family: family_of(&label),
                provider: label,
                layer: Layer::Env,
                evidence: format!("位于环境变量 {variable} 指向的目录之下"),
            });
        }
    }
    if let Some(provider) = cloud_name_hit(&normalized) {
        hits.push(CloudHit {
            family: family_of(&provider),
            provider,
            layer: Layer::Name,
            evidence: "路径中的目录名符合云同步根的命名".to_string(),
        });
    }
    if let Some(provider) = (probes.cloud_api)(&normalized) {
        hits.push(CloudHit {
            family: family_of(&provider),
            provider,
            layer: Layer::Api,
            evidence: "系统云文件 API 报告该路径属于同步根".to_string(),
        });
    }
    hits
}

/// 把同一提供方族的命中合并：`(显示名, 是否已确认, 依据列表)`。
fn merge_hits(hits: Vec<CloudHit>) -> Vec<(String, bool, Vec<String>)> {
    let mut merged: Vec<(String, String, bool, Vec<String>)> = Vec::new();
    for hit in hits {
        let confirmed = hit.layer == Layer::Api;
        match merged
            .iter_mut()
            .find(|(_, family, _, _)| *family == hit.family)
        {
            Some((provider, _, was_confirmed, evidence)) => {
                // 以云文件 API 报告的名称为准（它是系统注册的真实提供方名）。
                if confirmed {
                    *provider = hit.provider;
                }
                *was_confirmed |= confirmed;
                evidence.push(hit.evidence);
            }
            None => merged.push((hit.provider, hit.family, confirmed, vec![hit.evidence])),
        }
    }
    merged
        .into_iter()
        .map(|(provider, _, confirmed, evidence)| (provider, confirmed, evidence))
        .collect()
}

/// 对密钥目录与数据目录做位置分析，返回 `doctor` 的发现项（PLT-007）。
pub fn analyze_locations(key_dir: &Path, data_dir: &Path, probes: &Probes<'_>) -> Vec<Finding> {
    let mut out = Vec::new();
    match overlap(key_dir, data_dir) {
        Some(Overlap::Same) => out.push(
            Finding::warning(
                code::KEY_DIR_SAME_AS_DATA_DIR,
                "密钥目录与数据目录是同一个目录，拷走数据目录就等于连密钥一起拷走",
            )
            .with_fix("用 --key-dir 或环境变量 CLAIRMAP_KEY_DIR 把密钥目录指到数据目录之外")
            .with_path(key_dir),
        ),
        Some(Overlap::FirstInsideSecond) => out.push(
            Finding::warning(
                code::KEY_DIR_IN_DATA_DIR,
                "密钥目录位于数据目录之内，备份或同步数据目录时会带走密钥",
            )
            .with_fix("把密钥目录移到数据目录之外")
            .with_path(key_dir),
        ),
        Some(Overlap::SecondInsideFirst) => out.push(
            Finding::warning(
                code::DATA_DIR_IN_KEY_DIR,
                "数据目录位于密钥目录之内，备份或同步密钥目录时会带走数据",
            )
            .with_fix("把数据目录移到密钥目录之外")
            .with_path(data_dir),
        ),
        None => {}
    }
    for (what, path) in [("密钥目录", key_dir), ("数据目录", data_dir)] {
        for (provider, confirmed, evidence) in merge_hits(cloud_hits(path, probes)) {
            let (finding_code, verdict) = if confirmed {
                (code::CLOUD_SYNC_CONFIRMED, "位于云同步目录")
            } else {
                (code::CLOUD_SYNC_SUSPECTED, "疑似位于云同步目录")
            };
            out.push(
                Finding::warning(
                    finding_code,
                    format!(
                        "{what} {} {verdict}（{provider}）：{}",
                        path.display(),
                        evidence.join("；")
                    ),
                )
                .with_fix("改用不被同步的本地目录；确需保留时，在同步客户端里排除该目录")
                .with_path(path),
            );
        }
    }
    out
}

/// 用真实环境变量与系统云文件 API 判断一个路径是否位于云同步目录（SEC-014：`key export` 的警告用）。
///
/// 同一提供方的多层命中合并为一条：（显示名，是否已由云文件 API 确认）。路径可以尚不存在。
pub fn system_cloud_sync(path: &Path) -> Vec<(String, bool)> {
    let env = |name: &str| std::env::var_os(name);
    #[cfg(windows)]
    let cloud_api = |path: &Path| crate::win::cloud_sync_provider(path);
    #[cfg(unix)]
    let cloud_api = |_: &Path| None;
    let probes = Probes {
        env: &env,
        cloud_api: &cloud_api,
    };
    merge_hits(cloud_hits(path, &probes))
        .into_iter()
        .map(|(provider, confirmed, _)| (provider, confirmed))
        .collect()
}

/// 用真实环境变量与系统云文件 API 做位置分析（`doctor` 调用）。
pub fn analyze_system_locations(key_dir: &Path, data_dir: &Path) -> Vec<Finding> {
    let env = |name: &str| std::env::var_os(name);
    #[cfg(windows)]
    let cloud_api = |path: &Path| crate::win::cloud_sync_provider(path);
    #[cfg(unix)]
    let cloud_api = |_: &Path| None;
    analyze_locations(
        key_dir,
        data_dir,
        &Probes {
            env: &env,
            cloud_api: &cloud_api,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的假路径：根下的顶级目录，不依赖真实文件系统内容；两个平台的规范化行为一致。
    fn fake(tail: &str) -> PathBuf {
        let mut path = PathBuf::from("/");
        path.push("clairmap-platform-test");
        for part in tail.split('/').filter(|part| !part.is_empty()) {
            path.push(part);
        }
        path
    }

    fn env_of(pairs: &[(&str, PathBuf)]) -> impl Fn(&str) -> Option<OsString> + use<> {
        let pairs: Vec<(String, OsString)> = pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.clone().into_os_string()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        }
    }

    fn no_api(_: &Path) -> Option<String> {
        None
    }

    fn codes(findings: &[Finding]) -> Vec<&'static str> {
        findings.iter().map(|finding| finding.code).collect()
    }

    // REQ: PLT-007
    #[test]
    fn plt_007_overlap_compares_components_not_string_prefixes() {
        let keys = fake("data/clairmap/keys");
        let data = fake("data/clairmap");
        assert_eq!(overlap(&keys, &data), Some(Overlap::FirstInsideSecond));
        assert_eq!(overlap(&data, &keys), Some(Overlap::SecondInsideFirst));
        assert_eq!(overlap(&data, &data), Some(Overlap::Same));
        assert_eq!(overlap(&data, &fake("data/clairmap/")), Some(Overlap::Same));
        assert_eq!(
            overlap(&data, &fake("data/clairmap2")),
            None,
            "不能按字符串前缀判断"
        );
        assert_eq!(overlap(&fake("a/x"), &fake("b/x")), None);
    }

    #[test]
    fn plt_007_dot_segments_cannot_hide_an_overlap() {
        let data = fake("data/clairmap");
        assert_eq!(
            overlap(&fake("data/other/../clairmap"), &data),
            Some(Overlap::Same)
        );
        assert_eq!(
            overlap(&fake("data/./clairmap/./keys"), &data),
            Some(Overlap::FirstInsideSecond)
        );
        assert_eq!(
            overlap(&fake("data/clairmap/sub/../../clairmap2"), &data),
            None,
            "绕出去再绕回来不算重合"
        );
        // 越过根的 `..` 停在根上，不会 panic。
        let _ = normalize(&fake("../../../../../../../../x"));
    }

    #[test]
    fn plt_007_overlap_case_folding_depends_on_the_filesystem() {
        let lower = fake("data/clairmap");
        let upper = fake("DATA/Clairmap");
        assert_eq!(overlap_with_case(&lower, &upper, true), Some(Overlap::Same));
        assert_eq!(overlap_with_case(&lower, &upper, false), None);
        // 本平台的默认行为：Windows 与 macOS 不区分大小写。
        let expected = cfg!(any(windows, target_os = "macos"));
        assert_eq!(overlap(&lower, &upper).is_some(), expected);
    }

    #[test]
    fn plt_007_normalize_resolves_missing_tail_and_dot_segments() {
        let base = std::env::temp_dir();
        let missing = base.join("clairmap-platform-not-created-yet").join("keys");
        let normalized = normalize(&missing);
        assert!(
            !normalized.to_string_lossy().starts_with(r"\\?\"),
            "{normalized:?}"
        );
        assert!(normalized.ends_with(Path::new("clairmap-platform-not-created-yet").join("keys")));
        // 相对路径与绝对路径指向同一处时判为相同。
        let relative = Path::new("clairmap-platform-relative-check");
        let absolute = std::env::current_dir()
            .map(|dir| dir.join(relative))
            .unwrap_or_else(|_| relative.to_path_buf());
        assert_eq!(overlap(relative, &absolute), Some(Overlap::Same));
    }

    #[cfg(windows)]
    #[test]
    fn plt_007_verbatim_prefix_and_plain_form_are_the_same_path() {
        let temp = std::env::temp_dir();
        let verbatim = PathBuf::from(format!(r"\\?\{}", temp.display()));
        assert_eq!(overlap(&verbatim, &temp), Some(Overlap::Same));
        assert_eq!(
            overlap(
                Path::new(r"C:\Users\a\.clairmap"),
                Path::new(r"c:\users\A\.CLAIRMAP\")
            ),
            Some(Overlap::Same)
        );
        assert_eq!(overlap(Path::new(r"C:\a"), Path::new(r"D:\a")), None);
    }

    #[test]
    fn plt_007_env_roots_cover_onedrive_variants() {
        let env = env_of(&[
            ("OneDrive", fake("u/OneDrive")),
            ("OneDriveConsumer", fake("u/OneDrive")),
            ("OneDriveCommercial", fake("u/OneDrive - 公司")),
        ]);
        let roots = cloud_roots_from_env(&env);
        assert_eq!(roots.len(), 3);
        assert!(
            roots
                .iter()
                .any(|(label, _, variable)| label == "OneDrive（商业）"
                    && *variable == "OneDriveCommercial")
        );
        let empty = env_of(&[("OneDrive", PathBuf::new())]);
        assert!(cloud_roots_from_env(&empty).is_empty(), "空值不算");
        assert!(cloud_roots_from_env(&env_of(&[])).is_empty());
    }

    #[test]
    fn plt_007_name_heuristics_hit_common_sync_roots() {
        let yes = [
            "C:/Users/u/OneDrive - 某公司/密钥",
            "C:/Users/u/Dropbox (Personal)/k",
            "/home/u/Dropbox/k",
            "/Users/u/Library/Mobile Documents/com~apple~CloudDocs/k",
            "/Users/u/Library/CloudStorage/OneDrive-X/k",
            "D:/坚果云/我的坚果云/k",
            "D:/BaiduNetdiskWorkspace/k",
            "E:/阿里云盘/k",
            "/home/u/Nextcloud/k",
            "/home/u/Google Drive/k",
            "/home/u/pCloudDrive/k",
        ];
        for path in yes {
            assert!(cloud_name_hit(Path::new(path)).is_some(), "应命中：{path}");
        }
        let no = [
            "C:/Users/u/.clairmap",
            "C:/Users/u/OneDriveBackup/k",
            "/home/u/.clairmap",
            "D:/boxes/k",
            "D:/Documents/k",
            "/Users/u/Documents/Mobile Documents/k",
        ];
        for path in no {
            assert!(
                cloud_name_hit(Path::new(path)).is_none(),
                "不应命中：{path}"
            );
        }
    }

    #[test]
    fn plt_007_env_root_flags_paths_below_it_only_and_is_only_suspected() {
        let env = env_of(&[("OneDrive", fake("sync-root"))]);
        let probes = Probes {
            env: &env,
            cloud_api: &no_api,
        };
        let key_dir = fake("sync-root/Documents/keys");
        let data_dir = fake("local/data");
        let found = analyze_locations(&key_dir, &data_dir, &probes);
        assert_eq!(codes(&found), ["CLOUD_SYNC_SUSPECTED"], "{found:?}");
        assert_eq!(found[0].path.as_deref(), Some(key_dir.as_path()));
        assert!(found[0].message.contains("密钥目录") && found[0].message.contains("OneDrive"));
        assert!(found[0].fix.is_some());

        // 兄弟目录与同名前缀目录都不算。
        for outside in [fake("sync-root-backup/keys"), fake("other/keys")] {
            assert!(
                analyze_locations(&outside, &data_dir, &probes).is_empty(),
                "{outside:?}"
            );
        }
    }

    #[test]
    fn plt_007_cloud_api_layer_confirms_even_without_env_or_name() {
        let env = env_of(&[]);
        let root = fake("custom-sync");
        let api = |path: &Path| {
            normalize(path)
                .starts_with(normalize(&root))
                .then(|| "MyCloud".to_string())
        };
        let probes = Probes {
            env: &env,
            cloud_api: &api,
        };
        let found = analyze_locations(&fake("custom-sync/keys"), &fake("local/data"), &probes);
        assert_eq!(codes(&found), ["CLOUD_SYNC_CONFIRMED"], "{found:?}");
        assert!(found[0].message.contains("MyCloud"));
    }

    #[test]
    fn plt_007_layers_of_one_provider_merge_into_one_finding() {
        // OneDrive：环境变量 + 目录名 + 云文件 API 三层同时命中，只出一条，且因 API 命中而“已确认”。
        let root = fake("u/OneDrive");
        let env = env_of(&[
            ("OneDrive", root.clone()),
            ("OneDriveConsumer", root.clone()),
        ]);
        let api = |path: &Path| {
            normalize(path)
                .starts_with(normalize(&root))
                .then(|| "OneDrive".to_string())
        };
        let probes = Probes {
            env: &env,
            cloud_api: &api,
        };
        let found = analyze_locations(&root.join("keys"), &fake("local/data"), &probes);
        assert_eq!(codes(&found), ["CLOUD_SYNC_CONFIRMED"], "{found:?}");
        let message = &found[0].message;
        assert!(
            message.contains("环境变量")
                && message.contains("目录名")
                && message.contains("云文件 API"),
            "{message}"
        );

        // 去掉 API 层：同一提供方仍合并为一条，降为“疑似”。
        let probes = Probes {
            env: &env,
            cloud_api: &no_api,
        };
        let found = analyze_locations(&root.join("keys"), &fake("local/data"), &probes);
        assert_eq!(codes(&found), ["CLOUD_SYNC_SUSPECTED"], "{found:?}");

        // 不同提供方不合并：环境变量说 OneDrive，API 说另一家。
        let env = env_of(&[("OneDrive", fake("sync-root"))]);
        let api = |path: &Path| {
            normalize(path)
                .starts_with(normalize(&fake("sync-root")))
                .then(|| "MyCloud".to_string())
        };
        let probes = Probes {
            env: &env,
            cloud_api: &api,
        };
        let found = analyze_locations(&fake("sync-root/keys"), &fake("local/data"), &probes);
        assert_eq!(
            codes(&found),
            ["CLOUD_SYNC_SUSPECTED", "CLOUD_SYNC_CONFIRMED"],
            "{found:?}"
        );
    }

    #[test]
    fn plt_007_overlap_findings_for_key_and_data_dirs() {
        let env = env_of(&[]);
        let probes = Probes {
            env: &env,
            cloud_api: &no_api,
        };
        let data = fake("data/clairmap");
        let cases = [
            (data.clone(), "KEY_DIR_SAME_AS_DATA_DIR"),
            (data.join("keys"), "KEY_DIR_IN_DATA_DIR"),
        ];
        for (key, expected) in cases {
            let found = analyze_locations(&key, &data, &probes);
            assert_eq!(codes(&found), [expected], "{found:?}");
            assert!(found[0].fix.is_some() && found[0].path.is_some());
        }
        let found = analyze_locations(&fake("data"), &data, &probes);
        assert_eq!(codes(&found), ["DATA_DIR_IN_KEY_DIR"], "{found:?}");
        // 完全分离：没有任何发现。
        assert!(analyze_locations(&fake("keys/.clairmap"), &data, &probes).is_empty());
    }

    // REQ: PLT-011
    #[test]
    fn plt_011_overlap_inside_a_synced_dir_reports_every_finding_with_a_fix() {
        let env = env_of(&[("OneDrive", fake("u/OneDrive"))]);
        let probes = Probes {
            env: &env,
            cloud_api: &no_api,
        };
        let found = analyze_locations(
            &fake("u/OneDrive/app/keys"),
            &fake("u/OneDrive/app"),
            &probes,
        );
        assert_eq!(
            codes(&found),
            [
                "KEY_DIR_IN_DATA_DIR",
                "CLOUD_SYNC_SUSPECTED",
                "CLOUD_SYNC_SUSPECTED"
            ],
            "{found:?}"
        );
        assert!(found.iter().all(|finding| finding.fix.is_some()));
    }
}
