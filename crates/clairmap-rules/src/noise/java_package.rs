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
//!   或末段以 `Exception` / `Error` 结尾；
//! - **大小写**：域名不分大小写，主机名不会写成驼峰（`c.j.o.a.s.AlarmCorrelationService`、`SdkVersion.VERSION`、
//!   `LocalTime.of`）；末段不是已知顶级域（[`TLDS`]）而段里有大小写混写或全大写的是代码。`YouTube.com` 这类品牌写法的
//!   末段是已知顶级域，不压；
//! - **缩写的 logger 名**：至少两个单字母段（`c.j.o.a.s.…`、`c.c.p.…`）；
//! - **对象与模块路径的根**（`this.redis`、`sys.argv`、`module.exports`），末段不是已知顶级域；
//! - **配置占位符里的键**：值在 `${gateway.timeout:3000}`、`{{ .Values.image.repository }}`、`#{…}`、`%{…}` 里；
//! - **被截断的名字**：每一处出现后面都紧跟着连字符加数字或小写字母（`containerd.io-1.7.13`、`foo.example-bar`），
//!   或点加数字（`libssl.so.10`）——主机名里可以有连字符，真正的域名后面不会这样断开；
//! - **`$`**：Spring 代理类的名字（`Foo$$FastClassBySpringCGLIB$$1`），主机名里没有这个字符；
//! - **大小写的位置**（只对域名候选）：域名不分大小写，品牌写法至多把首段写成 `YouTube.com` 这样；首段小写而后面某段带大写
//!   （`v.Host`、`time.Local`、`o.Event`）、每一段都首字母大写（`Theme.Wallet`、`Dispatchers.IO`、`System.Text`）的是代码里的
//!   字段、类型与命名空间。后一种在代码块里一律算代码，别处只在末段不像主机顺序的域名时算（`Pengyu.Corp` 这类写法的内网域名保留）；
//!   全大写的（`EXAMPLE.COM`）是另一种写法的域名，不压；
//! - **单字母的段**：末段只有一个字符（`stdio.h`、`rc.d`，没有单字母的顶级域）；首段只有一个字母而末段不是已知顶级域
//!   也不是内网后缀（`v.skew`、`x.value`）；
//! - **资源路径与配置键的写法**：各段都是小写、末段不像主机顺序的域名，后面紧跟着 `/` 与路径或 `=` 加字母数字
//!   （`deployment.apps/gateway`、`namespaces/default`、`image.digest=sha256:…`）；
//! - **带点的中文**：末段也是中文时只保留国际化顶级域（`例子.中国`、`example.测试`），`r.姓名`、`张.三` 是字段名与人名。
//!
//! 清单与移动应用包元数据里键名就是包名的块（`manifest.@package`、`android.package`、`ios.bundle_id`）里的 `app_id`
//! ——它们是真正的应用标识。`app_id` 候选只按语句与取值判，形态本身不压：包名的形态与反向域名是同一回事。
//! 末段不是已知顶级域、又没有别的代码特征的名字（`api.staging`、`db.prod` 这类内网短名）不压。

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;

use super::tables::{
    CODE_ROOTS, DOTNET_ROOTS, HOST_SUFFIXES, IDN_TLDS, JAVASCRIPT_ROOTS, LANGUAGE_ROOTS,
    PYTHON_ROOTS, REVERSE_ROOTS, TLDS,
};
use super::util::{
    any_occurrence, ascii_labels, block_key, ends_with_word, last_key_segment, tail,
    token_occurrences, trim_gap, trim_gap_start,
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
        // Spring 代理类的名字（`Foo$$FastClassBySpringCGLIB$$1`）：主机名里没有 `$`。
        if ctx.value.contains('$') {
            return suppress(NAME);
        }
        let Some(labels) = ascii_labels(ctx.value, 2, 10) else {
            return non_ascii_verdict(ctx.value);
        };
        if ctx.entity_type == EntityType::AppId && is_package_key(ctx.block_kind) {
            return NoiseVerdict::Keep;
        }
        if ctx.value.starts_with("www.") || ctx.value.starts_with("WWW.") {
            return NoiseVerdict::Keep;
        }
        // 网址、协议相对地址与邮箱里的主机是真正的主机。
        if ctx.any_occurrence(ctx.value, |at| is_url_context(at.before)) {
            return NoiseVerdict::Keep;
        }
        if ctx.any_occurrence(ctx.value, |at| inside_placeholder(at.before)) {
            return suppress(NAME);
        }
        if statement_or_logger(ctx) || method_call(ctx, &labels) {
            return suppress(NAME);
        }
        if ctx.entity_type == EntityType::AppId {
            return NoiseVerdict::Keep;
        }
        let code_block = matches!(ctx.block_kind, BlockKind::Code { .. });
        if cut_identifier(ctx)
            || code_shape(ctx.value, &labels, code_block)
            || path_or_key_form(ctx, &labels)
            || bracketed_category(ctx, &labels)
        {
            suppress(NAME)
        } else {
            NoiseVerdict::Keep
        }
    }
}

/// 含非 ASCII 的域名候选：末段也是非 ASCII 时只保留国际化顶级域（[`IDN_TLDS`]）；末段是 ASCII 的
/// （`9月结算明细.csv`）是不是文件名由 [`super::filename_like_domain`] 判。
fn non_ascii_verdict(value: &str) -> NoiseVerdict {
    match value.rsplit_once('.') {
        Some((_, last)) if !last.is_ascii() && !IDN_TLDS.contains(&last) => suppress(NAME),
        _ => NoiseVerdict::Keep,
    }
}

/// 前面紧挨着 `://`、`//` 或 `@`：网址、协议相对地址或邮箱里的主机。
pub(crate) fn is_url_context(before: &str) -> bool {
    before.ends_with("://") || before.ends_with("//") || before.ends_with('@')
}

/// 值在配置的占位符里：前面最近的 `${`、`{{`、`#{`、`%{` 之后到值之前没有收尾的括号、空白或引号。
fn inside_placeholder(before: &str) -> bool {
    let opener = ["${", "{{", "#{", "%{"]
        .iter()
        .filter_map(|open| before.rfind(open))
        .max();
    let Some(at) = opener else {
        return false;
    };
    let inner = &before[at + 2..];
    inner.len() <= 96 && !inner.contains(['}', ' ', '\t', '"', '\'', '$'])
}

/// 候选是被截断的名字：每一处作为独立记号的出现后面都紧跟着“连字符加数字或小写字母”（`containerd.io-1.7.13`、
/// `foo.example-bar`）或“点加数字”（`libssl.so.10`）。真正的域名后面不会这样断开：主机名里可以有连字符与更多的段。
fn cut_identifier(ctx: &NoiseContext<'_>) -> bool {
    let mut found = false;
    let mut all_cut = true;
    token_occurrences(ctx.line, ctx.value, |at| {
        found = true;
        all_cut &= after_cuts_name(at.after);
    });
    found && all_cut
}

fn after_cuts_name(after: &str) -> bool {
    after.strip_prefix('-').is_some_and(|rest| {
        rest.starts_with(|c: char| c.is_ascii_digit() || c.is_ascii_lowercase())
    }) || after
        .strip_prefix('.')
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// 键名说明这一块的值就是包名：清单的 `package`、`applicationId`、iOS 的 `bundle id`、汇总元数据的 `android.package`。
fn is_package_key(kind: &clairmap_contracts::ir::BlockKind) -> bool {
    let Some(key) = block_key(kind) else {
        return false;
    };
    PACKAGE_KEYS
        .iter()
        .any(|name| last_key_segment(key).eq_ignore_ascii_case(name))
}

/// 键名说明值是应用包名的末段（不分大小写）。
const PACKAGE_KEYS: [&str; 12] = [
    "app_id",
    "appid",
    "application_id",
    "applicationid",
    "bundle_id",
    "bundleid",
    "namespace",
    "package",
    "package_name",
    "packagename",
    "pkg_name",
    "pkgname",
];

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
    let host_like = (last.len() == 2 || HOST_SUFFIXES.contains(&last.as_str())) && !logger;
    // 首段是类名形态的接收者（`LocalTime.of(`、`Map.of(`、`Arrays.asList(`），或语言 / 平台的代码根（`console.info(`）：
    // 方法的调用，末段像顶级域也不要紧。
    let code_root = CODE_ROOTS.contains(&labels[0].to_ascii_lowercase().as_str())
        || JAVASCRIPT_ROOTS.contains(&labels[0]);
    if host_like && !((class_like(labels[0]) && labels.len() >= 2) || code_root) {
        return false;
    }
    ctx.any_occurrence(ctx.value, |at| at.after.starts_with('('))
}

/// 资源路径与配置键的写法：各段都是小写、末段既不是已知顶级域也不是内网后缀，后面紧跟着 `/` 与路径（`deployment.apps/gateway`、
/// `namespaces/default`）或 `=` 加字母数字（`image.digest=sha256:…`）。`/host/path` 这种主机写法的末段是顶级域或内网后缀，不压。
fn path_or_key_form(ctx: &NoiseContext<'_>, labels: &[&str]) -> bool {
    let last = labels[labels.len() - 1];
    if labels
        .iter()
        .any(|label| label.bytes().any(|byte| byte.is_ascii_uppercase()))
        || known_tld(last)
        || host_like_last(labels)
    {
        return false;
    }
    ctx.any_occurrence(ctx.value, |at| {
        at.after.starts_with('/') && !at.after.starts_with("//") && at.after.len() > 1
            || at
                .after
                .strip_prefix('=')
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
    })
}

/// 日志行里方括号内的点号名字是 logger 或模块名（`INFO [report.verify] block-checksum: …`）：
/// 末段既不是已知顶级域也不是内网后缀时压。
fn bracketed_category(ctx: &NoiseContext<'_>, labels: &[&str]) -> bool {
    let last = labels[labels.len() - 1];
    if known_tld(last) || host_like_last(labels) {
        return false;
    }
    ctx.any_occurrence(ctx.value, |at| {
        at.before.ends_with('[') && at.after.starts_with(']')
    })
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

/// 驼峰写法的段：首字母之后还有大写字母（`AlarmCorrelationService`、`SdkVersion`、`FastClassBySpringCGLIB`）。
fn camel_case(label: &str) -> bool {
    label.bytes().skip(1).any(|byte| byte.is_ascii_uppercase())
        && label.bytes().any(|byte| byte.is_ascii_lowercase())
}

/// 全大写的段（`VERSION`、`IO`、`DEBUG`）：常量名。
fn all_caps(label: &str) -> bool {
    label.len() >= 2 && label.bytes().all(|byte| byte.is_ascii_uppercase())
}

/// 末段是已知的顶级域或内网后缀（[`TLDS`]，不分大小写）：只认纯字母的段。
fn known_tld(last: &str) -> bool {
    last.bytes().all(|byte| byte.is_ascii_alphabetic())
        && TLDS
            .binary_search(&last.to_ascii_lowercase().as_str())
            .is_ok()
}

/// 末段像真实顶级域或内网后缀：主机顺序的域名。
fn host_like_last(labels: &[&str]) -> bool {
    let last = labels[labels.len() - 1];
    last.len() == 2 && last.bytes().all(|byte| byte.is_ascii_lowercase())
        || HOST_SUFFIXES.contains(&last.to_ascii_lowercase().as_str())
}

/// 反向域名的根里不会有歧义的那几个：`com`、`org`、`net`、`io`、`cn`、`edu`、`gov`。
const REVERSE_ROOTS_UNAMBIGUOUS: [&str; 7] = ["cn", "com", "edu", "gov", "io", "net", "org"];

/// 只看形态（域名候选）。`code_block`：候选在代码块里。
fn code_shape(value: &str, labels: &[&str], code_block: bool) -> bool {
    let first_lower = labels[0].to_ascii_lowercase();
    let last = labels[labels.len() - 1];
    if value.starts_with("logging.level.") || exception_class(last) {
        return true;
    }
    let host_last = host_like_last(labels);
    let uppercase_start = |label: &str| {
        label
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_uppercase())
    };
    let any_byte = |label: &str, predicate: fn(u8) -> bool| label.bytes().any(predicate);
    // 大小写的位置：首段小写而后面某段带大写（`v.Host`、`time.Local`）；每一段都首字母大写（`Theme.Wallet`、`Dispatchers.IO`）。
    if (!uppercase_start(labels[0])
        && labels[1..]
            .iter()
            .any(|label| any_byte(label, |byte| byte.is_ascii_uppercase())))
        || (labels.iter().all(|label| uppercase_start(label))
            && labels
                .iter()
                .any(|label| any_byte(label, |byte| byte.is_ascii_lowercase()))
            && (code_block || !host_last))
    {
        return true;
    }
    // 单字母的段：末段只有一个字符（`stdio.h`、`rc.d`）；首段只有一个字母而末段不像主机顺序的域名（`v.skew`）。
    if last.len() == 1 || (labels[0].len() == 1 && !host_last) {
        return true;
    }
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
    if DOTNET_ROOTS.contains(&labels[0]) && labels.iter().all(|label| uppercase_start(label)) {
        return !host_last || uppercase_start(last);
    }
    if JAVASCRIPT_ROOTS.contains(&labels[0]) && labels.len() <= 4 && !host_last {
        return true;
    }
    // 末段不是已知顶级域，而段里有大小写混写或全大写的：代码里的类名、常量名（域名不分大小写，不会这样写）。
    if !known_tld(last)
        && labels
            .iter()
            .any(|label| camel_case(label) || all_caps(label))
    {
        return true;
    }
    // 类名.常量（`BuildConfig.DEBUG`、`TimeUnit.MILLISECONDS`、`Log.INFO`）：首段是驼峰的类名，末段全大写。
    if camel_case(labels[0]) && all_caps(last) {
        return true;
    }
    // 缩写的 logger 名（`c.j.o.a.s.AlarmCorrelationService`、`c.c.p.order.gateway.controller.X`）：至少两个单字母段。
    if labels.len() >= 3
        && labels[..labels.len() - 1]
            .iter()
            .filter(|label| label.len() == 1)
            .count()
            >= 2
    {
        return true;
    }
    // 对象、模块与属性路径的根（`this.redis`、`sys.argv`、`module.exports`），末段不是已知顶级域。
    !known_tld(last) && CODE_ROOTS.contains(&first_lower.as_str())
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(entity_type: EntityType, value: &str, line: &str) -> NoiseVerdict {
        JAVA_PACKAGE.judge(&NoiseContext {
            occurrence: None,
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
            NoiseVerdict::Suppress,
            "每一段都首字母大写、末段不像域名：正文里提到的是命名空间"
        );
        // app_id：清单里的包名不压，语句里的压
        let kind = BlockKind::KeyValue {
            key: "manifest.@package".to_string(),
        };
        assert_eq!(
            JAVA_PACKAGE.judge(&NoiseContext {
                occurrence: None,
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

    #[test]
    fn java_package_case_positions_single_letters_and_paths() {
        // REQ: EXT-008
        let code = BlockKind::Code {
            language: Some("go".to_string()),
        };
        let in_code = |value: &str, line: &str| {
            JAVA_PACKAGE.judge(&NoiseContext {
                occurrence: None,
                entity_type: EntityType::Domain,
                value,
                line,
                block_kind: &code,
                exclusions: &[],
            })
        };
        // 大小写的位置：首段小写而后面某段带大写
        assert_eq!(
            judge(
                EntityType::Domain,
                "v.Host",
                "return fmt.Sprintf(\"%s://%s:%d%s\", v.Host, v.Port, path)"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Domain, "time.Local", "loc := time.Local"),
            NoiseVerdict::Suppress
        );
        // 每一段都首字母大写：代码块里一律是代码，正文里末段不像域名时也是
        assert_eq!(
            in_code("Dispatchers.IO", "withContext(Dispatchers.IO) {"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            in_code("Theme.Wallet", "<style name=\"Theme.Wallet\" parent=\"\">"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "Oa.Pengyu.Corp",
                "域控制器 Oa.Pengyu.Corp 的管理员账号另存"
            ),
            NoiseVerdict::Keep,
            "正文里首字母都大写、末段是内网后缀的名字保留"
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "EXAMPLE.COM",
                "解析记录 EXAMPLE.COM 指向文档地址段"
            ),
            NoiseVerdict::Keep,
            "全大写的是另一种写法的域名"
        );
        // 单字母的段
        assert_eq!(
            judge(EntityType::Domain, "stdio.h", "#include <stdio.h>"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "rc.d",
                "drwxr-xr-x. 10 root root 127 May  6 09:12 rc.d"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "v.skew",
                "delta < -v.skew || delta > v.skew"
            ),
            NoiseVerdict::Suppress
        );
        // 资源路径与配置键的写法
        assert_eq!(
            judge(
                EntityType::Domain,
                "deployment.apps",
                "deployment.apps/gateway image updated"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "image.digest",
                "image.digest=sha256:73df5a8710b6d385e084c9d7a5d0a8e2f0c1d3e5b7a9b1c3d5e7f9a1b3c5d7e"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "gitlab.intranet",
                "仓库 gitlab.intranet/tools/deploy-scripts 已归档"
            ),
            NoiseVerdict::Keep,
            "`主机/路径` 的末段是内网后缀，不压"
        );
        // 带点的中文：只保留国际化顶级域
        assert_eq!(
            judge(
                EntityType::Domain,
                "r.姓名",
                "emp <- df[, c(\"r.姓名\", \"r.工号\")]"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Domain, "张.三", "经办人 张.三 已复核"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Domain, "例子.中国", "中文域名 例子.中国 已备案"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "example.测试",
                "国际化域名 example.测试"
            ),
            NoiseVerdict::Keep
        );
        // 日志行里方括号内的 logger 名
        assert_eq!(
            judge(
                EntityType::Domain,
                "report.verify",
                "2024-05-26 02:15:02 INFO [report.verify] block-checksum: 792eb8de rows=4096"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "grafana.example.info",
                "看板 [grafana.example.info](https://grafana.example.info/d/abc)"
            ),
            NoiseVerdict::Keep,
            "末段像域名的保留"
        );
    }

    #[test]
    fn java_package_code_shapes_and_truncated_names() {
        // REQ: EXT-008
        // 缩写的 logger 名、驼峰的类名与常量名、方法调用
        assert_eq!(
            judge(
                EntityType::Domain,
                "c.j.o.a.s.AlarmCorrelationService",
                "2024-05-22 10:00:00.000  WARN  [alarm-processor-1] c.j.o.a.s.AlarmCorrelationService  - alarm id=3f2a9c1d8e4b6a7f"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "LocalTime.of",
                "private static final LocalTime CUTOFF = LocalTime.of(12, 30);"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "JavaVersion.VERSION",
                "targetCompatibility JavaVersion.VERSION_17"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "this.redis",
                "return this.redis.opsForValue().get(key);"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "sys.argv",
                "environment = argv[1]  # 来自 sys.argv"
            ),
            NoiseVerdict::Suppress
        );
        // 占位符里的键、被截断的名字、`$`
        assert_eq!(
            judge(
                EntityType::Domain,
                "gateway.timeout",
                "@Value(\"${gateway.timeout:3000}\")"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "containerd.io",
                "containerd.io-1.7.13-3.1.el7.x86_64"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "Foo$$FastClassBySpringCGLIB$$1",
                "at cn.pengyu.pay.Foo$$FastClassBySpringCGLIB$$1.invoke(<generated>)"
            ),
            NoiseVerdict::Suppress
        );
        // 品牌写法、内网短名与真正的主机不压
        assert_eq!(
            judge(EntityType::Domain, "YouTube.com", "视频见 YouTube.com"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Domain, "api.staging", "预发布环境 api.staging"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "redis.pengyu.internal",
                "REDIS_HOST = \"redis.pengyu.internal\""
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "nexus.pengyu.example",
                "https://nexus.pengyu.example/repository/maven-public/"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "pay-gw.pengyu.example",
                "server_name pay-gw.pengyu.example;"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "Pengyu.Alerting.Jobs",
                "作业在 Pengyu.Alerting.Jobs 里"
            ),
            NoiseVerdict::Suppress,
            "每一段都首字母大写、末段不像域名：正文里提到的是命名空间"
        );
    }
}
