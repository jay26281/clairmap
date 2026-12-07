//! 个人身份信息与金融类规范值：phone、email、id_card、bank_card、social_account。

use super::CanonError;
use super::frozen::SOCIAL_ACCOUNT_NAMESPACES;
use super::util::{fold, trim_ascii_ws};

// ---------------------------------------------------------------------------------------------
// 电话号码
// ---------------------------------------------------------------------------------------------

/// 电话号码：大陆转 `+86` 加 11 位，其他按 E.164；短号码 `sc:<数字>`（ontology.md 2.2 的 phone 行）。
///
/// 大陆座机带区号时规范值是 E.164（`+86` 加去掉前导 0 的区号加本地号码）；没有区号的座机
/// 返回 [`CanonError::NotDeterministic`]。分机不进规范值（它是提及属性 `extension`），
/// 本函数在 `ext`、`转` 等分机标记处截断。
pub(crate) fn canonical_phone(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    if folded.is_empty() {
        return Err(CanonError::Invalid);
    }
    let without_extension = strip_extension_marker(&folded);
    let had_plus = without_extension.starts_with('+');
    let mut digits = String::with_capacity(without_extension.len());
    for ch in without_extension.chars() {
        match ch {
            '+' => {
                if !digits.is_empty() {
                    return Err(CanonError::Invalid);
                }
            }
            '0'..='9' => digits.push(ch),
            _ if ch.is_whitespace() || matches!(ch, '-' | '(' | ')' | '.' | '\u{00B7}' | '/') => {}
            _ => return Err(CanonError::Invalid),
        }
    }
    if digits.is_empty() {
        return Err(CanonError::Invalid);
    }

    if had_plus {
        return e164(&digits);
    }
    if let Some(rest) = digits.strip_prefix("00") {
        return e164(rest);
    }
    if digits.len() == 13
        && let Some(rest) = digits.strip_prefix("86")
        && is_mainland_mobile(rest)
    {
        return Ok(format!("+86{rest}"));
    }
    if is_mainland_mobile(&digits) {
        return Ok(format!("+86{digits}"));
    }
    if let Some(rest) = digits.strip_prefix('0') {
        // 大陆座机：0 + 区号 + 本地号码，去掉前导 0 后按 E.164。
        if (10..=12).contains(&digits.len()) {
            return Ok(format!("+86{rest}"));
        }
        return Err(CanonError::Invalid);
    }
    if (3..=6).contains(&digits.len()) {
        return Ok(format!("sc:{digits}"));
    }
    if (7..=15).contains(&digits.len()) {
        // 没有区号、也没有国家码的号码：可能是座机本地号，定不了。
        return Err(CanonError::NotDeterministic);
    }
    Err(CanonError::Invalid)
}

/// 11 位大陆手机号：`1[3-9]` 开头。
fn is_mainland_mobile(digits: &str) -> bool {
    digits.len() == 11
        && digits.as_bytes()[0] == b'1'
        && digits.as_bytes()[1].is_ascii_digit()
        && (b'3'..=b'9').contains(&digits.as_bytes()[1])
        && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn e164(digits: &str) -> Result<String, CanonError> {
    if !(7..=15).contains(&digits.len())
        || digits.starts_with('0')
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(CanonError::Invalid);
    }
    Ok(format!("+{digits}"))
}

/// 分机标记（`ext`、`ext.`、`x`、`转`、`#`）之后的部分丢弃：分机是属性，不进规范值。
fn strip_extension_marker(text: &str) -> &str {
    let lower = text.to_ascii_lowercase();
    if let Some(index) = lower.find("ext") {
        return text[..index].trim_end_matches(|c: char| c.is_whitespace() || c == '.' || c == '-');
    }
    if let Some(index) = text.find('转') {
        return &text[..index];
    }
    if let Some(index) = text.find('#') {
        return &text[..index];
    }
    if let Some(index) = lower.find(" x") {
        return &text[..index];
    }
    text
}

// ---------------------------------------------------------------------------------------------
// 邮箱
// ---------------------------------------------------------------------------------------------

/// 邮箱：域名部分按 domain 规范化，本地部分原样（ontology.md 2.2 的 email 行）。
pub(crate) fn canonical_email(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    let (local, domain) = folded.rsplit_once('@').ok_or(CanonError::Invalid)?;
    if local.is_empty()
        || local.len() > 64
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || local
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '@')
    {
        return Err(CanonError::Invalid);
    }
    let domain = super::network::canonical_domain(domain)?;
    if domain.starts_with("*.") {
        return Err(CanonError::Invalid);
    }
    Ok(format!("{local}@{domain}"))
}

// ---------------------------------------------------------------------------------------------
// 公民身份号码
// ---------------------------------------------------------------------------------------------

const ID_CARD_WEIGHTS: [u32; 17] = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
const ID_CARD_CHECK: &[u8] = b"10X98765432";

/// 公民身份号码：18 位，末位 X 大写；15 位转 18 位（ontology.md 2.2 的 id_card 行）。
/// 校验位按 GB 11643，出生日期必须合法。
///
/// 分组写法（聊天与表单里常见的 `110105 19491231 002X`、`110105-19491231-002X`）：数字之间的 ASCII 空格与 `-`
/// 只是分隔符，在长度判断之前去掉，去掉之后合法就算合法——首尾或连续出现的分隔符同样去掉；
/// 夹着别的字符（`_`、`.`、制表符、全角横线）的仍然判 [`CanonError::Invalid`]。
pub(crate) fn canonical_id_card(text: &str) -> Result<String, CanonError> {
    let number = strip_id_card_separators(trim_ascii_ws(text));
    let bytes = number.as_bytes();
    match bytes.len() {
        18 => {
            if !bytes[..17].iter().all(u8::is_ascii_digit)
                || !(bytes[17].is_ascii_digit() || bytes[17] == b'X')
            {
                return Err(CanonError::Invalid);
            }
            if id_card_check_char(&bytes[..17]) != Some(bytes[17]) {
                return Err(CanonError::Invalid);
            }
            check_id_birth_date(&bytes[6..14])?;
            Ok(number)
        }
        15 => {
            if !bytes.iter().all(u8::is_ascii_digit) {
                return Err(CanonError::Invalid);
            }
            let mut prefix = Vec::with_capacity(17);
            prefix.extend_from_slice(&bytes[..6]);
            prefix.extend_from_slice(b"19");
            prefix.extend_from_slice(&bytes[6..]);
            check_id_birth_date(&prefix[6..14])?;
            let check = id_card_check_char(&prefix).ok_or(CanonError::Invalid)?;
            prefix.push(check);
            String::from_utf8(prefix).map_err(|_| CanonError::Invalid)
        }
        _ => Err(CanonError::Invalid),
    }
}

/// 去掉身份号码里的 ASCII 空格与 `-`（只认半角的：全角横线、全角空格不是分隔符），
/// 其余字符按宽度折叠（全角数字转半角），末位 X 转大写。
fn strip_id_card_separators(text: &str) -> String {
    let separated: String = text.chars().filter(|c| *c != ' ' && *c != '-').collect();
    fold(&separated).to_ascii_uppercase()
}

fn id_card_check_char(prefix: &[u8]) -> Option<u8> {
    if prefix.len() != 17 || !prefix.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut sum = 0u32;
    for (byte, weight) in prefix.iter().zip(ID_CARD_WEIGHTS) {
        sum += u32::from(byte - b'0') * weight;
    }
    let index = usize::try_from(sum % 11).ok()?;
    ID_CARD_CHECK.get(index).copied()
}

fn check_id_birth_date(bytes: &[u8]) -> Result<(), CanonError> {
    if bytes.len() != 8 || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(CanonError::Invalid);
    }
    let number = |range: std::ops::Range<usize>| -> u32 {
        bytes[range]
            .iter()
            .fold(0u32, |acc, byte| acc * 10 + u32::from(byte - b'0'))
    };
    let (year, month, day) = (number(0..4), number(4..6), number(6..8));
    if !(1900..=2099).contains(&year) || !valid_date(year, month, day) {
        return Err(CanonError::Invalid);
    }
    Ok(())
}

fn valid_date(year: u32, month: u32, day: u32) -> bool {
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

// ---------------------------------------------------------------------------------------------
// 银行卡号
// ---------------------------------------------------------------------------------------------

/// 银行卡号：去空格与连字符，仅 PAN（ontology.md 2.2 的 bank_card 行）。
pub(crate) fn canonical_bank_card(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    let digits: String = folded
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if !(12..=19).contains(&digits.len()) || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CanonError::Invalid);
    }
    Ok(digits)
}

// ---------------------------------------------------------------------------------------------
// 社交与即时通讯账号
// ---------------------------------------------------------------------------------------------

/// 社交账号：`<平台>:<标识>`（ontology.md 2.2 的 social_account 行）。
///
/// 平台前缀在命名空间前缀表里（2.6）。不带前缀时只有 `wxid_` 开头的微信号能定平台；
/// 裸数字（QQ 号、微博 UID 等同形）返回 [`CanonError::NotDeterministic`]：冻结的纯函数不替规则
/// 猜平台，规则知道平台时把原始值拼成 `<平台>:<值>` 再调本函数（rulings.md V9）。
pub(crate) fn canonical_social_account(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    if folded.is_empty() || folded.contains('\0') {
        return Err(CanonError::Invalid);
    }
    let lower = folded.to_ascii_lowercase();
    if let Some((namespace, rest)) = lower.split_once(':') {
        if SOCIAL_ACCOUNT_NAMESPACES.contains(&namespace) {
            let rest = validate_handle(rest)?;
            return Ok(format!("{namespace}:{rest}"));
        }
        return Err(CanonError::Invalid);
    }
    if let Some(rest) = lower.strip_prefix("wxid_") {
        let rest = validate_handle(rest)?;
        return Ok(format!("wechat:wxid_{rest}"));
    }
    if (5..=12).contains(&lower.len()) && lower.bytes().all(|byte| byte.is_ascii_digit()) {
        // QQ 号、微博 UID 等裸数字同形，定不了平台。
        return Err(CanonError::NotDeterministic);
    }
    Err(CanonError::Invalid)
}

fn validate_handle(text: &str) -> Result<&str, CanonError> {
    if text.is_empty()
        || text.len() > 64
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(CanonError::Invalid);
    }
    Ok(text)
}
