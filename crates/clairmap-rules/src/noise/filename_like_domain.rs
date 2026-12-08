//! 形似域名的文件名被当成域名 → [`NoiseVerdict::Suppress`]（ADR-0039 D98 第 2 点）。
//!
//! `config.json`、`run.sh`、`README.md`、`app-2.3.1.jar` 的形态与域名相同，其中 `zip`、`sh`、`py`、`md`、`app` 还是真实的
//! 顶级域。判据是最后一段：常见文件扩展名（[`EXTENSIONS`]）就压；只在路径里才算扩展名的最后一段（[`PATH_ONLY_EXTENSIONS`]，
//! `init.d`、`rc.local`、`libssl.so`）要求候选紧挨在路径分隔符之后。
//!
//! 不压的：网址、协议相对地址与邮箱里的主机（前面紧挨着 `://`、`//`、`@`），`www.` 开头的名字。

use clairmap_contracts::ontology::EntityType;

use super::java_package::is_url_context;
use super::tables::{EXTENSIONS, PATH_ONLY_EXTENSIONS};
use super::util::{any_occurrence, ascii_labels};
use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static FILENAME_LIKE_DOMAIN: FilenameLikeDomain = FilenameLikeDomain;

pub(crate) const NAME: &str = "filename_like_domain";

pub(crate) struct FilenameLikeDomain;

impl NoiseFilter for FilenameLikeDomain {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if ctx.entity_type != EntityType::Domain {
            return NoiseVerdict::Keep;
        }
        let Some(labels) = ascii_labels(ctx.value, 2, 10) else {
            return NoiseVerdict::Keep;
        };
        let last = labels[labels.len() - 1].to_ascii_lowercase();
        let extension = EXTENSIONS.binary_search(&last.as_str()).is_ok();
        let path_only = !extension && PATH_ONLY_EXTENSIONS.contains(&last.as_str());
        if !extension && !path_only {
            return NoiseVerdict::Keep;
        }
        if ctx.value.starts_with("www.") || ctx.value.starts_with("WWW.") {
            return NoiseVerdict::Keep;
        }
        if any_occurrence(ctx.line, ctx.value, |at| {
            is_url_context(at.before) || at.before.ends_with("www.")
        }) {
            return NoiseVerdict::Keep;
        }
        if extension {
            return suppress(NAME);
        }
        if any_occurrence(ctx.line, ctx.value, |at| is_path_component(at.before)) {
            suppress(NAME)
        } else {
            NoiseVerdict::Keep
        }
    }
}

/// 前面紧挨着路径分隔符：`/etc/nginx/nginx.conf` 里的 `nginx.conf`、`C:\Windows\win.ini` 里的 `win.ini`。
/// `//example.com`（协议相对地址）与 `\\server\share`（UNC 的主机）不算。
fn is_path_component(before: &str) -> bool {
    (before.ends_with('/') && !before.ends_with("//"))
        || (before.ends_with('\\') && !before.ends_with("\\\\"))
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(value: &str, line: &str) -> NoiseVerdict {
        FILENAME_LIKE_DOMAIN.judge(&NoiseContext {
            entity_type: EntityType::Domain,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn filename_like_domain_extensions() {
        // REQ: EXT-008
        assert_eq!(
            judge(
                "config.json",
                "Resolved config.json, run.sh, setup.py from workspace"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("ci_build_20240520.log", "归档 ci_build_20240520.log"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                "AcctService.java",
                "AcctService.java:[12,8] import x is deprecated"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("nginx.conf", "配置 /etc/nginx/nginx.conf 已备份"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("init.d", "脚本放在 /etc/init.d 下"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("rc.local", "开机执行 /etc/rc.local"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                "libssl.so",
                "加载 /usr/lib/x86_64-linux-gnu/libssl.so.3 失败"
            ),
            NoiseVerdict::Suppress
        );
        // 真正的主机不压
        assert_eq!(
            judge("node.sh", "脚本下载：https://node.sh/install.sh"),
            NoiseVerdict::Keep
        );
        assert_eq!(judge("mail.zip", "联系 admin@mail.zip"), NoiseVerdict::Keep);
        assert_eq!(judge("www.app", "打开 www.app 查看"), NoiseVerdict::Keep);
        assert_eq!(
            judge(
                "pay-gw.pengyu.example",
                "GATEWAY = \"pay-gw.pengyu.example\";"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge("rc.local", "内网主机 rc.local 已下线"),
            NoiseVerdict::Keep
        );
    }
}
