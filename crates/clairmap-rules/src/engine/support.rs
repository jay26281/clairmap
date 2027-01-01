//! 有界的仲裁提示。只从匹配器和原结构生成，包声明的同名属性不能充当提示。

use clairmap_contracts::ontology::{AttributePair, EntityType};
use serde::{Deserialize, Serialize};

use super::rule::{CompiledRule, Matcher};
use super::util::{floor_char_boundary, key_last_segment};

const SUPPORT: &str = "_clairmap_arbitration_v1";
const MAX_BYTES: usize = 512;

/// 只存枚举化线索，不存键名、上下文原文或身份值。冲突的合并载荷不可推导。
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hint {
    pub structure: bool,
    pub context: bool,
    pub unsupported: bool,
    pub ambiguous: bool,
    pub wechat_phone: bool,
    pub low_entropy: bool,
    /// 账号原有的作用域来自同一记录的说明格，只用于保持身份。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub scope_from_password_note: bool,
}

const REMOVED_PASSWORD_NOTE_SCOPE: &str = "_clairmap_removed_password_note_scope";

pub fn is_internal(name: &str) -> bool {
    matches!(name, SUPPORT | REMOVED_PASSWORD_NOTE_SCOPE)
}

/// 旧作用域会改变发现编号。重抽只留这一个线索，供风险模块核对原有处置。
pub(super) fn mark_removed_password_note_scope(attributes: &mut Vec<AttributePair>) {
    attributes.push(AttributePair {
        name: REMOVED_PASSWORD_NOTE_SCOPE.into(),
        value: "true".into(),
    });
}

pub fn removed_password_note_scope(attributes: &[AttributePair]) -> bool {
    attributes
        .iter()
        .any(|attr| attr.name == REMOVED_PASSWORD_NOTE_SCOPE && attr.value == "true")
}

pub fn read(attributes: &[AttributePair]) -> Option<Hint> {
    let record = attributes.iter().find(|a| a.name == SUPPORT)?;
    if record.value.len() > MAX_BYTES {
        return None;
    }
    serde_json::from_str(&record.value).ok()
}

/// 只接受匹配器发出的唯一结构分组与角色。调用方还须核对来源和仲裁结果。
pub fn record_role(attributes: &[AttributePair]) -> Option<(&str, &str)> {
    let unique = |name: &str| {
        let mut values = attributes.iter().filter(|a| a.name == name);
        let value = values.next()?.value.as_str();
        values.next().is_none().then_some(value)
    };
    let group = unique("_record_group").filter(|group| {
        group.len() == 32
            && group
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })?;
    let role = unique("_record_role")?;
    read(attributes).filter(|hint| hint.structure && !hint.unsupported && !hint.ambiguous)?;
    Some((group, role))
}

/// 当前短句引用的上一条明确记录。只有匹配器生成的账号记录能带此键。
pub fn reused_record(attributes: &[AttributePair]) -> Option<&str> {
    let (own, role) = record_role(attributes)?;
    (role == "account").then_some(())?;
    let mut values = attributes
        .iter()
        .filter(|attribute| attribute.name == super::prose::REUSES);
    let from = values.next()?.value.as_str();
    (from != own
        && from.len() == 32
        && from
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && values.next().is_none())
    .then_some(from)
}
/// 已按单格核对的模型列，与物理第 0 行的确定性表头共享记录编号。
pub fn model_table_record(
    attrs: &mut Vec<AttributePair>,
    document: &str,
    table: &str,
    row: u32,
    kind: EntityType,
) {
    let role = match kind {
        EntityType::Host => "host",
        EntityType::Account => "account",
        EntityType::Credential => "credential",
        _ => return,
    };
    let group =
        super::matching::bind_group_id(document, Some(table), &format!("table:row:0:{row}"));
    attrs.extend([
        AttributePair {
            name: "_record_group".into(),
            value: group,
        },
        AttributePair {
            name: "_record_role".into(),
            value: role.into(),
        },
    ]);
    write(
        attrs,
        Hint {
            structure: true,
            ..Hint::default()
        },
    );
}

pub(super) fn write(attributes: &mut Vec<AttributePair>, hint: Hint) {
    attributes.retain(|a| a.name != SUPPORT);
    if hint != Hint::default()
        && let Ok(value) = serde_json::to_string(&hint)
    {
        attributes.push(AttributePair {
            name: SUPPORT.into(),
            value,
        });
    }
}

/// 紧邻左侧的键或标签（不同于取任意近邻词，因此不会把同一行上另一列的标签借给本项）。
fn near_key(prefix: &str) -> &str {
    let prefix = prefix.trim_end_matches([' ', '\t', ':', '：', '=', '"', '\'']);
    prefix
        .rsplit(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '.' | '-'))
        .next()
        .unwrap_or_default()
}

pub(super) fn from_match(
    entity: EntityType,
    value: &str,
    key: Option<&str>,
    line: &str,
    start: usize,
    rule: Option<&CompiledRule>,
) -> Hint {
    use EntityType as E;
    let start = floor_char_boundary(line, start.min(line.len()));
    let lo = floor_char_boundary(line, start.saturating_sub(128));
    let left = &line[lo..start];
    let label = key
        .map(key_last_segment)
        .unwrap_or_else(|| near_key(left.trim_end()));
    let label = label.to_ascii_lowercase();
    let with_rule = |id| rule.is_some_and(|rule| rule.reference == id);
    let mut structure = rule.is_some_and(|rule| matches!(rule.matcher, Matcher::KeyValue(_)));
    let context = rule
        .and_then(|rule| rule.context.as_ref())
        .is_some_and(|context| {
            let end = start.saturating_add(value.len()).min(line.len());
            let (required, weighted) = context.check(line, start, end, line.len());
            weighted || (context.required != 0 && required)
        });
    let named = |labels: &[&str]| labels.contains(&label.as_str());
    let mobile = named(&["imei", "imsi", "device_imei", "device_imsi"]);
    let card = named(&[
        "card",
        "pan",
        "card_number",
        "cardnumber",
        "credit_card",
        "银行卡号",
        "卡号",
        "信用卡号",
    ]);
    let secret = named(&[
        "secret",
        "appsecret",
        "app_secret",
        "client_secret",
        "clientsecret",
    ]);
    let hash = named(&[
        "password_hash",
        "passwordhash",
        "ntlm",
        "md5",
        "口令哈希",
        "密码哈希",
    ]);
    let reversible = [
        "clairmap.credential/cred.cisco-type7",
        "clairmap.credential/cred.cisco-enc",
        "clairmap.credential/cred.huawei-cipher",
    ]
    .into_iter()
    .any(with_rule);
    structure |= match entity {
        E::BankCard => card,
        E::MobileDeviceId => mobile,
        E::Credential => secret || reversible,
        E::PasswordHash => hash,
        E::AppId => {
            named(&[
                "applicationid",
                "application_id",
                "bundle_id",
                "bundle_name",
            ]) || key.is_some_and(|key| key == "android.package" || key.ends_with(".@package"))
        }
        E::Ip => named(&["ip", "ipv4", "ipv6", "ip_address", "host_ip"]),
        E::WebPath => named(&[
            "web_path",
            "url_path",
            "request_uri",
            "http_path",
            "endpoint",
        ]),
        E::Service => named(&["port", "listen", "server", "endpoint"]),
        _ => false,
    };
    let unsupported = match entity {
        E::BankCard => {
            let mut digits = value.bytes().filter(u8::is_ascii_digit);
            let amex = digits.next() == Some(b'3') && matches!(digits.next(), Some(b'4' | b'7'));
            mobile || (value.bytes().filter(u8::is_ascii_digit).count() == 15 && (!amex || !card))
        }
        E::AppId => {
            key.is_some_and(|key| {
                key.eq_ignore_ascii_case("java.package")
                    || key.eq_ignore_ascii_case("kotlin.package")
            }) || (key.is_none()
                && matches!(label.as_str(), "package" | "import")
                && !left.contains(['=', ':', '：']))
        }
        E::Ip => named(&[
            "version",
            "oid",
            "firmware_version",
            "app_version",
            "build_version",
        ]),
        E::Service => named(&["time", "clock", "timestamp", "时间"]),
        E::WebPath => {
            named(&[
                "file_path",
                "filepath",
                "file",
                "local_path",
                "filesystem_path",
                "文件路径",
            ]) || value.as_bytes().get(1) == Some(&b':')
                || value.contains('\\')
        }
        E::PasswordHash => secret,
        _ => false,
    };
    let wechat_phone = matches!(entity, E::SocialAccount | E::Phone)
        && named(&[
            "wechat",
            "wechat_id",
            "wechat_account",
            "微信号",
            "weixin",
            "weixin_id",
        ])
        && crate::validate::check(&clairmap_contracts::rulepack::Validator::Phone, value);
    let low_entropy = matches!(entity, E::Credential | E::PasswordHash)
        && (named(&["cvv", "cvv2", "cvc", "pin", "otp", "验证码", "短信验证码"])
            || (value.len() <= 6 && value.bytes().all(|byte| byte.is_ascii_digit())));
    Hint {
        structure,
        context,
        unsupported,
        ambiguous: false,
        wechat_phone,
        low_entropy,
        scope_from_password_note: false,
    }
}
