//! 占位符与文档模板里的假值 → [`NoiseVerdict::Example`]（EXT-008 的前半；ADR-0039 D98 第 1 点）。
//!
//! 配置模板、接口文档、教程里的值不是秘密：`<password>`、`${DB_PASSWORD}`、`your_api_key_here`、`xxxxxx`、`********`、
//! `changeme`、`string`、`null`。它们**不丢弃**：打 `example` 标记、置信度封顶 0.3，使用者仍能看到这一处。
//! 掩码号码（`138****1234`）由引擎按掩码处理，这里只看凭据、访问密钥、口令哈希、Webhook、账号与连接串：
//!
//! - 整个值是占位符：模板定界符包着（`<…>`、`${…}`、`{{…}}`、`%{…}`），以 `your_` / `your-` / `your` 起头或以 `_here` 收尾，
//!   整串是同一个字符（`xxxxxx`、`********`、`••••`、`...`），或是说明性的词（`changeme`、`placeholder`、`string`、`null`、
//!   `redacted`、`略`、`同上`、`待定`）；
//! - 连接串里带着占位符，或口令部分是 `password` / `pass` / `your_password` 这类词（`user:password@host`、
//!   `Password=changeme;`）。
//!
//! 真实世界里也常用的弱口令（`password`、`admin`、`123456`、`test`）不算占位符：那是真实的弱口令发现。

use clairmap_contracts::ontology::EntityType;

use super::tables::PLACEHOLDER_WORDS;
use super::{NoiseContext, NoiseFilter, NoiseVerdict};

pub(crate) static PLACEHOLDER: Placeholder = Placeholder;

pub(crate) const NAME: &str = "placeholder";

pub(crate) struct Placeholder;

impl NoiseFilter for Placeholder {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        let value = ctx.value.trim();
        let placeholder = match ctx.entity_type {
            EntityType::Credential
            | EntityType::AccessKey
            | EntityType::PasswordHash
            | EntityType::Account => is_placeholder_token(value),
            EntityType::ConnectionString => connection_placeholder(value),
            EntityType::Webhook => {
                value.len() <= 8 && is_placeholder_token(value)
                    || value.contains("${")
                    || value.contains("{{")
                    || (value.contains('<') && value.contains('>'))
                    || has_run(value, 'x', 4)
                    || has_run(value, 'X', 4)
                    || value.contains("your")
            }
            // 配置里带变量的地址（nginx 的 `https://$host$request_uri`、`http://${UPSTREAM}/api`）：占位符，不是具体的地址。
            EntityType::Url | EntityType::Service | EntityType::Domain => has_variable(value),
            _ => false,
        };
        if placeholder {
            NoiseVerdict::Example
        } else {
            NoiseVerdict::Keep
        }
    }
}

impl Placeholder {
    /// 只由整格的口令提及调用；原值仍用于归并、定位和处置。
    pub(crate) fn judge_password_cell(&self, value: &str) -> NoiseVerdict {
        if is_password_note(value) {
            NoiseVerdict::Example
        } else {
            NoiseVerdict::Keep
        }
    }
}

const PASSWORD_CELL_NOTES: &[&str] = &[
    "无",
    "暂无",
    "-",
    "--",
    "—",
    "——",
    "/",
    "已修改",
    "已更改",
    "已更换",
    "已改",
    "已重置",
    "已交接",
    "未启用",
    "不适用",
    "走统一登录",
    "统一登录",
    "单点登录",
    "同堡垒机",
    "同域账号",
    "动态口令",
    "动态令牌",
    "短信验证码",
];

/// 对整格比较。只剥一对配套的外括号，不改提及原文。
pub(crate) fn is_password_note(value: &str) -> bool {
    let value = value.trim();
    let value = [('(', ')'), ('（', '）'), ('[', ']'), ('【', '】')]
        .into_iter()
        .find_map(|(open, close)| value.strip_prefix(open)?.strip_suffix(close))
        .map_or(value, str::trim);
    if PASSWORD_CELL_NOTES.contains(&value) {
        return true;
    }
    let length = value.chars().take(25).count();
    if length > 24 || value.contains(['\r', '\n']) {
        return false;
    }
    if let Some(location) = ["见", "详见", "参见", "请见", "存于", "存放于", "保存在"]
        .into_iter()
        .find_map(|prefix| value.strip_prefix(prefix))
        && password_note_location(location.trim())
    {
        return true;
    }
    let recipient = ["已交给", "已移交", "已转交"]
        .into_iter()
        .find_map(|prefix| value.strip_prefix(prefix));
    let responsible = (length <= 12 && value.ends_with("托管"))
        || (length <= 16 && recipient.is_some_and(|name| !name.trim().is_empty()));
    responsible && !has_password_token(value)
}

/// 连写的口令可能含有 @、# 等符号，不能用这些符号拆开字母与数字。
fn has_password_token(value: &str) -> bool {
    // 汉字和空白分隔说明文字。全角字母与数字也可能是口令的一部分。
    static BOUNDARY: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[\p{Han}\s]").expect("口令说明分隔符"));
    BOUNDARY.split(value).any(|part| {
        part.chars().take(6).count() == 6
            && part.chars().any(char::is_alphabetic)
            && part.chars().any(char::is_numeric)
    })
}

fn password_note_location(value: &str) -> bool {
    const PLACES: &[&str] = &[
        "密码本",
        "密码库",
        "口令本",
        "台账",
        "表",
        "附件",
        "附表",
        "附录",
        "备注",
        "文档",
        "手册",
        "说明",
        "工单",
        "保险柜",
        "信封",
        "邮件",
        "系统",
        "平台",
        "堡垒机",
    ];
    let location_text = |text: &str| {
        text.chars()
            .all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '_')
    };
    if let Some((name, extension)) = value.rsplit_once('.')
        && !name.is_empty()
        && location_text(name)
        && matches!(
            extension.to_ascii_lowercase().as_str(),
            "xlsx" | "docx" | "pdf" | "txt"
        )
    {
        return true;
    }
    PLACES.iter().any(|place| {
        value.match_indices(place).any(|(start, _)| {
            let (before, rest) = value.split_at(start);
            let suffix = rest[place.len()..].trim();
            location_text(before)
                && !has_password_token(before)
                && (suffix.is_empty() || password_note_number(suffix))
        })
    })
}

fn password_note_number(number: &str) -> bool {
    let number = number
        .strip_prefix('（')
        .and_then(|s| s.strip_suffix('）'))
        .or_else(|| number.strip_prefix('(').and_then(|s| s.strip_suffix(')')))
        .map_or(number, str::trim);
    let Some(digit) = number.find(|c: char| c.is_ascii_digit()) else {
        return false;
    };
    let (prefix, digits) = number.split_at(digit);
    let prefix = prefix.strip_suffix(['-', '#']).unwrap_or(prefix);
    prefix.len() <= 8
        && prefix.bytes().all(|b| b.is_ascii_uppercase())
        && digits
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

/// 值里有变量引用：`$host`、`${VAR}`（`$` 后面是字母或 `{`）。
fn has_variable(value: &str) -> bool {
    value
        .bytes()
        .zip(value.bytes().skip(1))
        .any(|(byte, next)| byte == b'$' && (next.is_ascii_alphabetic() || next == b'{'))
}

/// 整个值是占位符。
fn is_placeholder_token(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    if (word.starts_with('<') && word.ends_with('>'))
        || ["${", "$(", "{{", "{%", "%{", "%(", "@{", "<%", "%["]
            .iter()
            .any(|open| word.starts_with(open))
    {
        return true;
    }
    // Jasypt 一类的 `ENC(…)`：密文或变量名的引用，不是明文；值里有省略号（`fb470dd9…（已作废）`）的是截断的摘录。
    if (word.len() > 5 && word.starts_with("ENC(") && word.ends_with(')')) || word.contains('…') {
        return true;
    }
    let lower = word.to_ascii_lowercase();
    if lower.starts_with("your_")
        || lower.starts_with("your-")
        || lower.starts_with("your ")
        || lower.ends_with("_here")
        || lower.ends_with("-here")
        || PLACEHOLDER_WORDS.contains(&lower.as_str())
    {
        return true;
    }
    let chars = word.chars().collect::<Vec<char>>();
    ['x', 'X', '*', '•', '·', '.', '_'].into_iter().any(|c| {
        let minimum = if c == 'x' || c == 'X' { 3 } else { 4 };
        chars.len() >= minimum && chars.iter().all(|ch| *ch == c)
    })
}

/// 值里连续出现至少 `count` 个 `c`。
fn has_run(text: &str, c: char, count: usize) -> bool {
    text.contains(&c.to_string().repeat(count))
}

/// 连接串里带着占位符，或口令部分是说明性的词。
fn connection_placeholder(value: &str) -> bool {
    if value.contains("${") || value.contains("{{") || (value.contains('<') && value.contains('>'))
    {
        return true;
    }
    // `user:pass@host`：最后一个 `@` 之前、 scheme 与 `//` 之后的那一段，冒号后面是口令
    if let Some((credentials, _)) = value.rsplit_once('@') {
        let after_scheme = credentials.rsplit("//").next().unwrap_or(credentials);
        if let Some((_, password)) = after_scheme.split_once(':')
            && !password.is_empty()
            && pass_placeholder(password)
        {
            return true;
        }
    }
    // `password=…;`、`Pwd: …`：口令键值对的值
    let lower = value.to_ascii_lowercase();
    for key in [
        "password=",
        "passwd=",
        "pwd=",
        "password:",
        "passwd:",
        "pwd:",
    ] {
        let mut from = 0usize;
        while let Some(at) = lower[from..].find(key) {
            let start = from + at + key.len();
            let rest = &value[start..];
            let end = rest.find([';', '\n']).unwrap_or(rest.len());
            if pass_placeholder(rest[..end].trim()) {
                return true;
            }
            from = start;
        }
    }
    false
}

/// 连接串口令位置上的占位词。
fn pass_placeholder(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    is_placeholder_token(word)
        || matches!(
            lower.as_str(),
            "pass"
                | "password"
                | "passwd"
                | "secret"
                | "yourpassword"
                | "your-password"
                | "mypassword"
                | "none"
                | "null"
        )
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(entity_type: EntityType, value: &str) -> NoiseVerdict {
        PLACEHOLDER.judge(&NoiseContext {
            entity_type,
            value,
            line: value,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn placeholder_shapes() {
        // REQ: EXT-008
        assert_eq!(
            judge(EntityType::Credential, "<password>"),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(EntityType::Credential, "${DB_PASSWORD}"),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(EntityType::Credential, "your_api_key_here"),
            NoiseVerdict::Example
        );
        // 测试样本·虚拟数据：加密引用与截断的摘录。
        assert_eq!(
            judge(EntityType::Credential, "ENC(FIXTURE_DB_PASSWORD)"),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                "fb47fixt…（已作废，见工单 CHG-0000）"
            ),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(EntityType::Credential, "ENC2026x!"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Credential, "xxxxxx"),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(EntityType::Credential, "********"),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(EntityType::Credential, "changeme"),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(EntityType::AccessKey, "YOUR_ACCESS_KEY"),
            NoiseVerdict::Example
        );
        assert_eq!(judge(EntityType::Account, "${USER}"), NoiseVerdict::Example);
        assert_eq!(
            judge(
                EntityType::ConnectionString,
                "jdbc:mysql://user:password@db.example:3306/app"
            ),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(
                EntityType::ConnectionString,
                "Server=db.example;Database=app;User Id=app;Password=changeme;"
            ),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(
                EntityType::Webhook,
                "https://hooks.example.com/services/T00000000/B00000000/XXXXXXXXXXXXXXXXXXXXXXXX"
            ),
            NoiseVerdict::Example
        );
        // 真实的值与弱口令不是占位符
        assert_eq!(
            judge(EntityType::Credential, "Lc#Core2026"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Credential, "password"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Credential, "Admin@123"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Credential, "138****1234x"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::ConnectionString,
                "jdbc:mysql://app:LcPass2026@192.0.2.10:3306/appdb"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(judge(EntityType::Phone, "138****1234"), NoiseVerdict::Keep);
    }

    #[test]
    fn ext_008_password_note_limits_preserve_ambiguous_values() {
        for note in [
            format!("详见{}密码本", "甲".repeat(22)),
            format!("{}托管", "甲".repeat(11)),
            format!("已移交{}", "甲".repeat(14)),
            "已交给李四Ｋｘ７＠ｍＱ２ｐ".into(),
            "ЖкЛ456托管".into(),
            "已交给李四Kx7@mQ2p".into(),
            "（（见密码本））".into(),
            "见山是山123".into(),
            "见面表白520".into(),
            "见密码本A234bc".into(),
            "没有".into(),
            "未设置".into(),
        ] {
            assert!(!is_password_note(&note), "{note}");
        }
        assert!(is_password_note(&format!("详见{}密码本", "甲".repeat(19))));
        assert!(is_password_note(&format!("{}托管", "甲".repeat(10))));
        assert!(is_password_note(&format!("已移交{}", "甲".repeat(13))));
    }

    #[test]
    fn placeholder_variables_in_addresses() {
        // REQ: EXT-008
        assert_eq!(
            judge(EntityType::Url, "https://$host$request_uri"),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(EntityType::Service, "${UPSTREAM}:8080"),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(
                EntityType::Url,
                "https://pay.pengyu.example/order/detail?id=1024"
            ),
            NoiseVerdict::Keep
        );
    }
}
