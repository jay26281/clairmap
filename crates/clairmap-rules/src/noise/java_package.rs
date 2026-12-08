//! 包名、import、类全名、logger 名与点号连接的代码标识符，被当成域名或 `app_id` 候选 → [`NoiseVerdict::Suppress`]。
//!
//! Java / Kotlin 的 `package` 与 `import` 语句、栈帧与 logger 名里的类全名（`cn.pengyu.trade.service.TradeService`）
//! 与反向域名的包名（`org.apache.commons.lang3`）是最常见的一类：它们符合域名的形态，却不是主机。判据分三层：
//!
//! - **语句**：行首是 `package` / `import` / `namespace` / `using` / `from … import`，值是其中的点号连接的名字；
//!   栈帧行（`at cn.pengyu…run(…)`）、`getLogger(…)` 与 `<Logger name="…">` 里的名字；
//! - **取值**：名字后面紧跟着 `(`（`StringUtils.isBlank(`、`JSON.parse(`），是方法调用而不是主机；
//! - **形态**（只对域名候选）：第一段是顶级域一样的根、后面还有两段以上（`com.example.app`、`org.apache.commons`、
//!   `io.netty.channel`），或第一段是语言 / 平台的包根（`java.util`、`android.content`、`kotlinx.coroutines`），
//!   或末段是类名而第一段是 .NET / Python / JavaScript 的常见根（`System.Text.Json`、`pathlib.Path`、`console.log`），
//!   或末段以 `Exception` / `Error` 结尾。
//!
//! 不压的：网址、协议相对地址与邮箱里的主机（前面紧挨着 `://`、`//`、`@`），`www.` 开头的名字；
//! 清单与移动应用包元数据里键名就是包名的块（`manifest.@package`、`android.package`、`ios.bundle_id`）里的 `app_id`
//! ——它们是真正的应用标识。`app_id` 候选只按语句与取值判，形态本身不压：包名的形态与反向域名是同一回事。

use clairmap_contracts::ontology::EntityType;

use super::tables::{
    DOTNET_ROOTS, HOST_SUFFIXES, JAVASCRIPT_ROOTS, LANGUAGE_ROOTS, PYTHON_ROOTS, REVERSE_ROOTS,
};
use super::util::{
    any_occurrence, ascii_labels, block_key, ends_with_word, key_last_segment_lower, tail,
    trim_gap, trim_gap_start,
};
use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static JAVA_PACKAGE: JavaPackage = JavaPackage;

pub(crate) const NAME: &str = "java_package";

pub(crate) struct JavaPackage;

impl NoiseFilter for JavaPackage {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if !matches!(ctx.entity_type, EntityType::Domain | EntityType::AppId) {
            return NoiseVerdict::Keep;
        }
        let Some(labels) = ascii_labels(ctx.value, 2, 10) else {
            return NoiseVerdict::Keep;
        };
        if ctx.entity_type == EntityType::AppId && is_package_key(ctx.block_kind) {
            return NoiseVerdict::Keep;
        }
        if ctx.value.starts_with("www.") || ctx.value.starts_with("WWW.") {
            return NoiseVerdict::Keep;
        }
        // 网址、协议相对地址与邮箱里的主机是真正的主机。
        if any_occurrence(ctx.line, ctx.value, |at| is_url_context(at.before)) {
            return NoiseVerdict::Keep;
        }
        if statement_or_logger(ctx) || method_call(ctx, &labels) {
            return suppress(NAME);
        }
        if ctx.entity_type == EntityType::AppId {
            return NoiseVerdict::Keep;
        }
        if code_shape(ctx.value, &labels) {
            suppress(NAME)
        } else {
            NoiseVerdict::Keep
        }
    }
}

/// 前面紧挨着 `://`、`//` 或 `@`：网址、协议相对地址或邮箱里的主机。
pub(crate) fn is_url_context(before: &str) -> bool {
    before.ends_with("://") || before.ends_with("//") || before.ends_with('@')
}

/// 键名说明这一块的值就是包名：清单的 `package`、`applicationId`、iOS 的 `bundle id`、汇总元数据的 `android.package`。
fn is_package_key(kind: &clairmap_contracts::ir::BlockKind) -> bool {
    let Some(key) = block_key(kind) else {
        return false;
    };
    matches!(
        key_last_segment_lower(key).as_str(),
        "app_id"
            | "appid"
            | "application_id"
            | "applicationid"
            | "bundle_id"
            | "bundleid"
            | "namespace"
            | "package"
            | "package_name"
            | "packagename"
            | "pkg_name"
            | "pkgname"
    )
}

/// 语句、栈帧与 logger 名。
fn statement_or_logger(ctx: &NoiseContext<'_>) -> bool {
    let line = ctx.line;
    let trimmed = line.trim_start();
    let frame_line = trimmed.starts_with("at ");
    any_occurrence(line, ctx.value, |at| {
        at.before.len() <= 160
            && (is_statement(at.before, at.after)
                || (frame_line && trim_gap(at.before) == "at")
                || ends_with_word(at.before, "Caused by")
                || is_logger_name(at.before))
    })
}

/// 行首是 `package` / `import` / `namespace` / `using` / `from`，关键字与值之间只有代码字符。
fn is_statement(before: &str, after: &str) -> bool {
    let text = before.trim_start();
    let keyword = ["package", "import", "namespace", "using", "from"]
        .into_iter()
        .find(|keyword| {
            text.starts_with(keyword) && text[keyword.len()..].starts_with([' ', '\t'])
        });
    let Some(keyword) = keyword else {
        return false;
    };
    // Python 的 `from x.y import z` 与 C# 的 `using X.Y;`：值后面还要有 `import` / `;` 才算语句，
    // 否则英文里的 “from example.com”“using example.com” 会被误压。
    match keyword {
        "from" => starts_with_word(after, "import"),
        "using" => after.trim_start().starts_with(';'),
        _ => true,
    }
}

fn starts_with_word(text: &str, word: &str) -> bool {
    let text = trim_gap_start(text);
    text.starts_with(word)
        && !text[word.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
}

/// `LoggerFactory.getLogger("…")`、`<Logger name="…">`：logger 的名字。
fn is_logger_name(before: &str) -> bool {
    let window = tail(before, 96);
    if window.contains("getLogger") {
        return true;
    }
    let trimmed = trim_gap(window);
    ends_with_word(trimmed, "name") && tail(trimmed, 40).to_ascii_lowercase().contains("logger")
}

/// 名字后面紧跟着 `(`：方法调用、构造器、注解后的调用，不是主机。末段像顶级域（`example.com(`）时不算，
/// 除非是 logger 的调用（`LOGGER.info(`、`log.debug(`：`info`、`dev` 这类方法名恰好也是顶级域）。
fn method_call(ctx: &NoiseContext<'_>, labels: &[&str]) -> bool {
    let last = labels[labels.len() - 1].to_ascii_lowercase();
    let logger = matches!(
        labels[0],
        "LOGGER" | "Logger" | "logger" | "LOG" | "Log" | "log"
    );
    if (last.len() == 2 || HOST_SUFFIXES.contains(&last.as_str())) && !logger {
        return false;
    }
    any_occurrence(ctx.line, ctx.value, |at| at.after.starts_with('('))
}

/// 类名：首字母大写的标识符。
fn class_like(label: &str) -> bool {
    label
        .as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_uppercase())
        && label.len() >= 2
}

/// 末段是 `…Exception` / `…Error`：异常类。
fn exception_class(last: &str) -> bool {
    class_like(last) && (last.ends_with("Exception") || last.ends_with("Error"))
}

/// 末段像真实顶级域或内网后缀：主机顺序的域名。
fn host_like_last(labels: &[&str]) -> bool {
    let last = labels[labels.len() - 1];
    last.len() == 2 && last.bytes().all(|byte| byte.is_ascii_lowercase())
        || HOST_SUFFIXES.contains(&last.to_ascii_lowercase().as_str())
}

/// 反向域名的根里不会有歧义的那几个：`com`、`org`、`net`、`io`、`cn`、`edu`、`gov`。
const REVERSE_ROOTS_UNAMBIGUOUS: [&str; 7] = ["cn", "com", "edu", "gov", "io", "net", "org"];

/// 只看形态（域名候选）。
fn code_shape(value: &str, labels: &[&str]) -> bool {
    let first_lower = labels[0].to_ascii_lowercase();
    let last = labels[labels.len() - 1];
    if value.starts_with("logging.level.") || exception_class(last) {
        return true;
    }
    let host_last = host_like_last(labels);
    // 根是没有歧义的顶级域时，只有国家顶级域（两个字母）作末段才可能是主机顺序（`com.cn`）；`com.example.app`
    // 的末段 `app` 虽然也是顶级域，`com.example` 不是可注册的名字，仍是反向域名。
    if REVERSE_ROOTS_UNAMBIGUOUS.contains(&first_lower.as_str()) {
        return last.len() != 2;
    }
    if LANGUAGE_ROOTS.contains(&first_lower.as_str()) {
        return !host_last;
    }
    // `app`、`dev` 这类根只在三段以上才算反向域名，且末段不像顶级域。
    if labels.len() >= 3 && REVERSE_ROOTS.contains(&first_lower.as_str()) {
        return !host_last;
    }
    if PYTHON_ROOTS.contains(&first_lower.as_str()) {
        return !host_last && class_like(last);
    }
    let uppercase_start = |label: &str| {
        label
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_uppercase())
    };
    if DOTNET_ROOTS.contains(&labels[0]) && labels.iter().all(|label| uppercase_start(label)) {
        return !host_last || uppercase_start(last);
    }
    JAVASCRIPT_ROOTS.contains(&labels[0]) && labels.len() <= 4 && !host_last
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(entity_type: EntityType, value: &str, line: &str) -> NoiseVerdict {
        JAVA_PACKAGE.judge(&NoiseContext {
            entity_type,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn java_package_shapes_and_statements() {
        // REQ: EXT-008
        assert_eq!(
            judge(
                EntityType::Domain,
                "org.apache.commons.lang3.StringUtils",
                "调用 org.apache.commons.lang3.StringUtils.isBlank(s)"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "com.example.app",
                "包名 com.example.app"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Domain, "java.util.Date", "new java.util.Date()"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "LOGGER.info",
                "LOGGER.info(\"settled\")"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "log.debug",
                "log.debug(\"timing {}\", ms)"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "grafana.example.info",
                "看板 https://grafana.example.info/d/abc"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "android.permission.INTERNET",
                "权限 android.permission.INTERNET"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "System.Text.Json",
                "using System.Text.Json;"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Domain, "console.log", "console.log(x)"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "cn.pengyu",
                "<groupId>cn.pengyu</groupId>"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "cn.pengyu.trade.service.TradeService.run",
                "    at cn.pengyu.trade.service.TradeService.run(TradeService.java:148)"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "cn.pengyu.trade.service",
                "LOG = LoggerFactory.getLogger(\"cn.pengyu.trade.service\");"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "cn.pengyu.refund.model",
                "package cn.pengyu.refund.model;"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "django.core.exceptions",
                "from django.core.exceptions import ValidationError"
            ),
            NoiseVerdict::Suppress
        );
        // 真正的主机不压
        assert_eq!(
            judge(
                EntityType::Domain,
                "pay-gw.pengyu.example",
                "GATEWAY = \"pay-gw.pengyu.example\";"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Domain, "dev.azure.com", "镜像源 dev.azure.com"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Domain, "com.cn", "域名 com.cn"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "java.sun.com",
                "文档 https://java.sun.com/x"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "redis.cache.prod",
                "连接 redis.cache.prod"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "example.com",
                "访问 https://example.com/app.js"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "Pengyu.Alerting.Jobs",
                "namespace Pengyu.Alerting.Jobs;"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "Pengyu.Alerting.Jobs",
                "作业在 Pengyu.Alerting.Jobs 里"
            ),
            NoiseVerdict::Keep
        );
        // app_id：清单里的包名不压，语句里的压
        let kind = BlockKind::KeyValue {
            key: "manifest.@package".to_string(),
        };
        assert_eq!(
            JAVA_PACKAGE.judge(&NoiseContext {
                entity_type: EntityType::AppId,
                value: "cn.pengyu.app",
                line: "cn.pengyu.app",
                block_kind: &kind,
                exclusions: &[],
            }),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::AppId,
                "cn.pengyu.trade.service",
                "package cn.pengyu.trade.service;"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::AppId, "cn.pengyu.app", "包名：cn.pengyu.app"),
            NoiseVerdict::Keep
        );
    }
}
