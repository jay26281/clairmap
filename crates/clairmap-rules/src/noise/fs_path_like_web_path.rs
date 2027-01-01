//! 文件系统路径与日期被当成 `web_path` → [`NoiseVerdict::Suppress`]（ADR-0039 D98 第 2 点；EXT-012 的“文件系统路径对 web_path”）。
//!
//! `/etc/passwd`、`/usr/lib/…`、`C:\Windows\…`、`\\server\share` 与 URL 的路径形态相同，`/2024/05/20` 这种带斜杠的日期也一样。
//! 判据只看形态：
//!
//! - 以文件系统的根开头：`/etc/`、`/usr/`、`/var/`、`/opt/`、`/home/`、`/root/`、`/tmp/`、`/dev/`、`/proc/`、`/sys/`、
//!   `/bin/`、`/sbin/`、`/lib/`…（两段以上），或单独一段的 `/etc`、`/usr`、`/var`、`/bin`（`/home`、`/tmp`、`/root` 单独一段时
//!   更像网站的首页路径，不压）；macOS 的 `/System/`、`/Library/`、`/Applications/`、`/Users/`、`/Volumes/`、`/private/`，
//!   Windows 的 `C:\`、`D:/`、UNC 的 `\\server\share`、`%SystemRoot%`；相对路径 `./x`、`../x`、`~/x`；
//! - 日期：`2024/05/20`、`/2024/05/20`、`20/05/2024`（年月日都在合法范围里，后面不再接路径）；
//! - 以只会出现在文件系统里的扩展名结尾：`.log`、`.conf`、`.pem`、`.key`、`.so`、`.dll`…
//!
//! 不压的：行里带 scheme 的（`http://target/etc/passwd` 这样的扫描输出、接口清单——路径就是网站目录），
//! 表格单元（扫描报告的路径列，看不到同一行的网址）。

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;

use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static FS_PATH_LIKE_WEB_PATH: FsPathLikeWebPath = FsPathLikeWebPath;

pub(crate) const NAME: &str = "fs_path_like_web_path";

/// 单独一段时更像网站首页路径的根：`/root`、`/tmp`（要两段以上才算）。`/home` 不收：`/home/settings` 这类网站路径很常见。
const ROOTS_NEED_PATH: [&str; 2] = ["root", "tmp"];

/// 文件系统的根（小写；macOS 与 Windows 的根比较时也不分大小写）。
/// 网站资源的扩展名：以文件系统的根开头的路径若以它们结尾，不按文件系统路径压。
const WEB_EXTENSIONS: [&str; 16] = [
    "asp", "aspx", "cgi", "css", "htm", "html", "jsp", "js", "json", "php", "rss", "svg", "xml",
    "woff", "xlsx", "do",
];

const FS_ROOTS: [&str; 30] = [
    "applications",
    "bin",
    "boot",
    "dev",
    "etc",
    "lib",
    "lib32",
    "lib64",
    "library",
    "lost+found",
    "media",
    "mnt",
    "opt",
    "private",
    "proc",
    "program files",
    "programdata",
    "root",
    "run",
    "sbin",
    "snap",
    "srv",
    "sys",
    "system",
    "tmp",
    "users",
    "usr",
    "var",
    "volumes",
    "windows",
];

pub(crate) struct FsPathLikeWebPath;

impl NoiseFilter for FsPathLikeWebPath {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if ctx.entity_type != EntityType::WebPath {
            return NoiseVerdict::Keep;
        }
        // 扫描输出与接口清单：行里带 scheme，或块是表格的单元。
        if ctx.line.contains("://") || matches!(ctx.block_kind, BlockKind::TableCell { .. }) {
            return NoiseVerdict::Keep;
        }
        let value = ctx.value.trim_end_matches('/');
        if fs_shape(value) || date_shape(value) {
            suppress(NAME)
        } else {
            NoiseVerdict::Keep
        }
    }
}

/// 文件系统的路径：绝对路径的根、盘符、UNC、环境变量、相对路径。
fn fs_shape(value: &str) -> bool {
    if value.len() >= 3 {
        let drive = value.as_bytes();
        if drive[1] == b':'
            && (drive[2] == b'\\' || drive[2] == b'/')
            && drive[0].is_ascii_alphabetic()
        {
            return true;
        }
        if value.starts_with("\\\\") || value.starts_with("//") || value.starts_with("%") {
            return true;
        }
        if ["./", "../", "~/", ".\\", "..\\", "~\\"]
            .iter()
            .any(|prefix| value.starts_with(prefix))
        {
            return true;
        }
    }
    let Some(rest) = value.strip_prefix('/').or_else(|| value.strip_prefix('\\')) else {
        return false;
    };
    let (root, path) = rest
        .split_once(['/', '\\'])
        .map_or((rest, None), |(root, path)| (root, Some(path)));
    if !FS_ROOTS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(root))
    {
        return false;
    }
    match path {
        None => !ROOTS_NEED_PATH
            .iter()
            .any(|known| known.eq_ignore_ascii_case(root)),
        Some(path) => path.is_empty() || fs_extension(value),
    }
}

/// 以文件系统的根开头的两段以上路径都是文件系统路径；这个函数只在末段带扩展名时再确认一下扩展名不像网站资源
/// （`/etc/nginx/…`、`/usr/lib/…` 下面不会有 `.php`、`.html`、`.asp` 这类网站资源）。
fn fs_extension(value: &str) -> bool {
    let name = value.rsplit(['/', '\\']).next().unwrap_or(value);
    match name.rsplit_once('.') {
        Some((_, extension)) => !WEB_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension)),
        None => true,
    }
}

/// 带斜杠的日期：`2024/05/20`、`/2024/05/20`、`20/05/2024`、`05/20/2024`。单独的 `2024/05` 与后面还接路径的
/// （`/2024/05/20/my-post`）可能是网站的归档路径，不算。
fn date_shape(value: &str) -> bool {
    let rest = value.strip_prefix('/').unwrap_or(value);
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.len() != 3
        || !parts.iter().all(|part| {
            (1..=4).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
        })
    {
        return false;
    }
    let numbers: Vec<u32> = parts.iter().filter_map(|part| part.parse().ok()).collect();
    if numbers.len() != 3 {
        return false;
    }
    let year_first = (1990..=2099).contains(&numbers[0])
        && (1..=12).contains(&numbers[1])
        && (1..=31).contains(&numbers[2]);
    let year_last = (1990..=2099).contains(&numbers[2])
        && (1..=12).contains(&numbers[1])
        && (1..=31).contains(&numbers[0]);
    year_first || year_last
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(value: &str, line: &str) -> NoiseVerdict {
        FS_PATH_LIKE_WEB_PATH.judge(&NoiseContext {
            occurrence: None,
            entity_type: EntityType::WebPath,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn fs_path_like_web_path_shapes() {
        // REQ: EXT-008
        assert_eq!(
            judge("/etc/passwd", "账号表见 /etc/passwd"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                "/usr/lib/x86_64-linux-gnu",
                "库目录 /usr/lib/x86_64-linux-gnu"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("/var/log/messages", "结果见 /var/log/messages"),
            NoiseVerdict::Suppress
        );
        assert_eq!(judge("/etc", "配置在 /etc 下"), NoiseVerdict::Suppress);
        assert_eq!(
            judge(
                "C:\\Windows\\System32\\drivers\\etc\\hosts",
                "文件 C:\\Windows\\System32\\drivers\\etc\\hosts"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("/opt/jiuyu/nms/alarm.log", "日志 /opt/jiuyu/nms/alarm.log"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("/2024/05/20", "发布日期 /2024/05/20"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("2024/05/20", "报表日期 2024/05/20"),
            NoiseVerdict::Suppress
        );
        // 网站目录不压
        assert_eq!(
            judge("/api/v1/users", "接口 /api/v1/users"),
            NoiseVerdict::Keep
        );
        assert_eq!(judge("/home", "首页 /home"), NoiseVerdict::Keep);
        assert_eq!(
            judge("/home/settings", "个人设置 /home/settings"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge("/etc/view.html", "页面 /etc/view.html"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge("/etc/passwd", "GET http://192.0.2.10/etc/passwd [200]"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge("/admin/login", "后台 /admin/login"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                "/2024/05/20/release-notes",
                "文章 /2024/05/20/release-notes"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            FS_PATH_LIKE_WEB_PATH.judge(&NoiseContext {
                occurrence: None,
                entity_type: EntityType::WebPath,
                value: "/etc/passwd",
                line: "/etc/passwd",
                block_kind: &BlockKind::TableCell {
                    row: 2,
                    column: 1,
                    row_span: 1,
                    col_span: 1,
                },
                exclusions: &[],
            }),
            NoiseVerdict::Keep
        );
    }
}
