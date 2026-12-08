//! 形似域名的文件名被当成域名 → [`NoiseVerdict::Suppress`]（ADR-0039 D98 第 2 点）。
//!
//! 形似邮箱的两类也在这里压：git 的 scp 写法（`git@git.pengyu.example:order/gateway.git`，`git@` 后面是主机、冒号后面是仓库）
//! 与 systemd 的模板单元名（`getty@tty1.service`）。邮箱候选只看这两类，域名部分是别的扩展名（`user@foo.app`）不压；
//! `getty@tty1.service` 里的域名部分 `tty1.service`（`@` 后面、末段是单元后缀）也压。
//!
//! `config.json`、`run.sh`、`README.md`、`app-2.3.1.jar` 的形态与域名相同，其中 `zip`、`sh`、`py`、`md`、`app` 还是真实的
//! 顶级域。判据是最后一段：常见文件扩展名（[`EXTENSIONS`]）就压；只在路径里才算扩展名的最后一段（[`PATH_ONLY_EXTENSIONS`]，
//! `init.d`、`rc.local`、`libssl.so`）要求候选紧挨在路径分隔符之后。通配写法 `*.yml`、`*.conf` 是文件的通配符，
//! 只有 `*.example.com` 这样的才是通配域名。前面各段可以含非 ASCII：中文文件名 `9月寄售结算明细.csv`、`付款通知模板.docx`
//! 同样只看最后一段。
//!
//! 不压的：网址、协议相对地址与邮箱里的主机（前面紧挨着 `://`、`//`、`@`），`www.` 开头的名字。

use clairmap_contracts::ontology::EntityType;

use super::java_package::is_url_context;
use super::tables::{EXTENSIONS, PATH_ONLY_EXTENSIONS, UNIT_SUFFIXES};
use super::util::{any_occurrence, ascii_labels, ascii_last_label};
use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static FILENAME_LIKE_DOMAIN: FilenameLikeDomain = FilenameLikeDomain;

pub(crate) const NAME: &str = "filename_like_domain";

pub(crate) struct FilenameLikeDomain;

impl NoiseFilter for FilenameLikeDomain {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if ctx.entity_type == EntityType::Email {
            return if email_lookalike(ctx) {
                suppress(NAME)
            } else {
                NoiseVerdict::Keep
            };
        }
        if ctx.entity_type != EntityType::Domain {
            return NoiseVerdict::Keep;
        }
        let Some(last) = ascii_last_label(ctx.value) else {
            // `*.yml`：通配符加扩展名，是文件的通配符
            return match ctx.value.strip_prefix("*.") {
                Some(name) if ascii_labels(name, 1, 1).is_some() => {
                    let last = name.to_ascii_lowercase();
                    if EXTENSIONS.binary_search(&last.as_str()).is_ok() {
                        suppress(NAME)
                    } else {
                        NoiseVerdict::Keep
                    }
                }
                _ => NoiseVerdict::Keep,
            };
        };
        let extension = EXTENSIONS.binary_search(&last.as_str()).is_ok();
        let path_only = !extension && PATH_ONLY_EXTENSIONS.contains(&last.as_str());
        if !extension && !path_only {
            return NoiseVerdict::Keep;
        }
        if ctx.value.starts_with("www.") || ctx.value.starts_with("WWW.") {
            return NoiseVerdict::Keep;
        }
        // `getty@tty1.service`：`@` 后面、末段是单元后缀的域名部分是模板单元名，不是邮箱的主机。
        let unit_suffix = UNIT_SUFFIXES.contains(&last.as_str());
        if any_occurrence(ctx.line, ctx.value, |at| {
            (is_url_context(at.before) && !(at.before.ends_with('@') && unit_suffix))
                || at.before.ends_with("www.")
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

/// 版本管理工具的 scp 写法里的用户名：`git@host:path`、`ssh@host:path`。
const VCS_USERS: [&str; 5] = ["git", "ssh", "hg", "svn", "bzr"];

/// 邮箱候选是 git 的 scp 写法，或域名部分是 systemd 的模板单元名。
fn email_lookalike(ctx: &NoiseContext<'_>) -> bool {
    let Some((local, domain)) = ctx.value.rsplit_once('@') else {
        return false;
    };
    if VCS_USERS.contains(&local.to_ascii_lowercase().as_str())
        && any_occurrence(ctx.line, ctx.value, |at| at.after.starts_with(':'))
    {
        return true;
    }
    let Some(last) = domain.rsplit('.').next() else {
        return false;
    };
    UNIT_SUFFIXES.contains(&last.to_ascii_lowercase().as_str())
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

    #[test]
    fn filename_like_domain_globs_and_more_extensions() {
        // REQ: EXT-008
        assert_eq!(
            judge("*.yml", "find . -name '*.yml' -o -name '*.xml'"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("win.ini", "C:\\Windows\\win.ini"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                "proguard-rules.pro",
                "proguardFiles getDefaultProguardFile('proguard-android-optimize.txt'), 'proguard-rules.pro'"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("gateway.git", "git@git.pengyu.example:order/gateway.git"),
            NoiseVerdict::Suppress
        );
        // 通配域名不是文件
        assert_eq!(
            judge("*.example.test", "证书覆盖通配域名 *.example.test"),
            NoiseVerdict::Keep
        );
    }

    #[test]
    fn filename_like_domain_email_lookalikes() {
        // REQ: EXT-008
        let kind = BlockKind::Paragraph;
        let judge_email = |value: &str, line: &str| {
            FILENAME_LIKE_DOMAIN.judge(&NoiseContext {
                entity_type: EntityType::Email,
                value,
                line,
                block_kind: &kind,
                exclusions: &[],
            })
        };
        assert_eq!(
            judge_email(
                "git@git.pengyu.example",
                "git config remote.origin.url git@git.pengyu.example:order/gateway.git"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge_email(
                "getty@tty1.service",
                "getty@tty1.service loaded active running"
            ),
            NoiseVerdict::Suppress
        );
        // 真正的邮箱不压
        assert_eq!(
            judge_email("ops@pengyu.example", "联系人 ops@pengyu.example"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge_email("git@example.com", "写邮件给 git@example.com"),
            NoiseVerdict::Keep,
            "没有冒号后面的仓库路径时是邮箱"
        );
    }

    #[test]
    fn filename_like_domain_non_ascii_names_and_unit_parts() {
        // REQ: EXT-008
        assert_eq!(
            judge("明细.csv", "9月寄售结算明细.csv 已导出"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge("通知.模板.docx", "附件：付款通知.模板.docx"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                "cron.hourly",
                "drwxr-xr-x.  2 root root   76 May  6 09:12 cron.hourly"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                "tty1.service",
                "  getty@tty1.service      loaded active running Getty on tty1"
            ),
            NoiseVerdict::Suppress,
            "`@` 后面、末段是单元后缀的是模板单元名"
        );
        assert_eq!(
            judge("ops.example.zip", "联系 release@ops.example.zip 获取"),
            NoiseVerdict::Keep,
            "`@` 后面、末段不是单元后缀的可能是邮箱的主机，不压"
        );
        // 非 ASCII 的末段交给 java_package（国际化域名）
        assert_eq!(judge("例子.中国", "中文域名 例子.中国"), NoiseVerdict::Keep);
    }
}
