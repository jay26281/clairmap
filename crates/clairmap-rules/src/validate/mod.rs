//! 校验器（ADR-0039 D96 第 1 点）。
//!
//! 规则的 `validators` 全部通过才算命中；没有校验器的规则置信度减 0.1。
//! 校验器只看值本身，不看上下文；号码类按公开算法（校验位）校验，不查网络、不读文件。
//!
//! 格式类校验器复用 [`crate::canon`] 的规范化结果（域名、邮箱、URL、MAC、身份证、统一社会信用代码），
//! 保证“能产出规范值”与“校验通过”是同一套规则。

mod data;

use base64::Engine;
use sha2::{Digest, Sha256};
use sha3::Keccak256;

use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rulepack::Validator;

use crate::canon::{CanonInput, Scope, canonical};

/// 校验器是否通过。
pub fn check(validator: &Validator, value: &str) -> bool {
    match validator {
        Validator::Luhn => luhn_valid(value),
        Validator::IdCard => canon_ok(EntityType::IdCard, value),
        Validator::Uscc => canon_ok(EntityType::Uscc, value),
        Validator::Ipv4 => looks_ipv4(value),
        Validator::Ipv6 => looks_ipv6(value),
        Validator::Domain => canon_ok(EntityType::Domain, value),
        Validator::Email => canon_ok(EntityType::Email, value),
        Validator::Url => canon_ok(EntityType::Url, value),
        Validator::Mac => canon_ok(EntityType::Mac, value),
        Validator::Phone => is_mainland_mobile(value),
        Validator::Port => port_valid(value),
        Validator::WebPath => web_path_valid(value),
        Validator::Imei => imei_valid(value),
        Validator::Imsi => imsi_valid(value),
        Validator::Iccid => iccid_valid(value),
        Validator::Mrz => mrz_valid(value),
        Validator::Plate => plate_valid(value),
        Validator::Vin => vin_valid(value),
        Validator::Iban => iban_valid(value),
        Validator::Base58check => base58check_valid(value),
        Validator::Bech32 => bech32_valid(value),
        Validator::Eip55 => eip55_valid(value),
        Validator::Bip39 => bip39_valid(value),
        Validator::Bitlocker => bitlocker_valid(value),
        Validator::Cve => cve_valid(value),
        Validator::IcpProvince => data::province_matches(value.trim()),
        Validator::Purl => purl_valid(value),
        Validator::SshPubkey => ssh_pubkey_valid(value),
        Validator::Spki => spki_valid(value),
        Validator::Jwt => jwt_valid(value),
        Validator::Uuid => uuid_valid(value),
        Validator::Base32 => base32_valid(value),
        Validator::Base64 => base64_valid(value),
        Validator::AdminDivision => admin_division_valid(value),
        // M1 先按通用形态校验；s8-b2 的平台注册表合入后按各平台的正则与 id_kind 收紧。
        Validator::PlatformId => platform_id_valid(value),
    }
}

fn canon_ok(entity_type: EntityType, value: &str) -> bool {
    canonical(
        entity_type,
        &CanonInput {
            raw: value,
            scope: Scope::NotScoped,
            worker_fingerprint: None,
        },
    )
    .is_ok()
}

// ---------------------------------------------------------------------------------------------
// 网络
// ---------------------------------------------------------------------------------------------

fn looks_ipv4(value: &str) -> bool {
    let value = value.trim();
    let parts: Vec<&str> = value.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 3
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && part.parse::<u16>().is_ok_and(|number| number <= 255)
        })
}

fn looks_ipv6(value: &str) -> bool {
    let value = value.trim();
    let value = match value.split_once('%') {
        Some((address, zone)) if !zone.is_empty() => address,
        Some(_) => return false,
        None => value,
    };
    value.parse::<core::net::Ipv6Addr>().is_ok()
}

fn port_valid(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && value.parse::<u16>().is_ok()
}

fn web_path_valid(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && value.len() <= 4096
        && value.starts_with('/')
        && !value
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
}

// ---------------------------------------------------------------------------------------------
// 账号与号码
// ---------------------------------------------------------------------------------------------

/// Luhn 校验：从最右位起，每隔一位加倍。
fn luhn_valid(value: &str) -> bool {
    let digits: Vec<u32> = value
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_digit(10))
        .collect::<Option<Vec<u32>>>()
        .unwrap_or_default();
    if !(12..=19).contains(&digits.len()) {
        return false;
    }
    luhn_sum_matches(&digits, 0)
}

/// `digits` 的 Luhn 和能否被 10 整除。`offset` 是最右一位在“加倍序列”里的位置。
fn luhn_sum_matches(digits: &[u32], offset: usize) -> bool {
    let mut sum = 0u32;
    for (index, digit) in digits.iter().rev().enumerate() {
        let mut digit = *digit;
        if (index + offset) % 2 == 1 {
            digit *= 2;
            if digit > 9 {
                digit -= 9;
            }
        }
        sum += digit;
    }
    sum.is_multiple_of(10)
}

/// 大陆手机号段：11 位、`1[3-9]` 开头；接受 `+86` / `86` / 分隔符。
fn is_mainland_mobile(value: &str) -> bool {
    let folded: String = value
        .chars()
        .map(|c| match c {
            '\u{3000}' => ' ',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .collect();
    let mut digits: String = folded
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '(' | ')' | '.'))
        .collect();
    if let Some(rest) = digits.strip_prefix('+') {
        digits = rest.to_string();
    }
    if let Some(rest) = digits.strip_prefix("0086") {
        digits = rest.to_string();
    } else if let Some(rest) = digits.strip_prefix("86")
        && rest.len() == 11
    {
        digits = rest.to_string();
    }
    digits.len() == 11
        && digits.as_bytes()[0] == b'1'
        && (b'3'..=b'9').contains(&digits.as_bytes()[1])
        && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn imei_valid(value: &str) -> bool {
    let digits: Vec<u32> = value
        .trim()
        .chars()
        .map(|c| c.to_digit(10))
        .collect::<Option<Vec<u32>>>()
        .unwrap_or_default();
    digits.len() == 15 && luhn_sum_matches(&digits, 0)
}

fn imsi_valid(value: &str) -> bool {
    let value = value.trim();
    (14..=15).contains(&value.len())
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && (b'2'..=b'9').contains(&value.as_bytes()[0])
}

fn iccid_valid(value: &str) -> bool {
    let digits: Vec<u32> = value
        .trim()
        .chars()
        .map(|c| c.to_digit(10))
        .collect::<Option<Vec<u32>>>()
        .unwrap_or_default();
    (19..=20).contains(&digits.len()) && luhn_sum_matches(&digits, 0)
}

// ---------------------------------------------------------------------------------------------
// 机读旅行证件（MRZ）
// ---------------------------------------------------------------------------------------------

/// MRZ 的校验位：权重 7、3、1 循环；数字 0–9，字母 A–Z 为 10–35，`<` 为 0。
fn mrz_check_digit(chars: &[u8]) -> Option<u8> {
    let mut sum = 0u32;
    for (index, byte) in chars.iter().enumerate() {
        let value = match byte {
            b'0'..=b'9' => u32::from(byte - b'0'),
            b'A'..=b'Z' => u32::from(byte - b'A') + 10,
            b'<' => 0,
            _ => return None,
        };
        sum += value * [7, 3, 1][index % 3];
    }
    u8::try_from(sum % 10).ok()
}

fn check_mrz_position(line: &[u8], check_index: usize, from: usize, to: usize) -> bool {
    let Some(expected) = mrz_check_digit(&line[from..to]) else {
        return false;
    };
    line.get(check_index) == Some(&(b'0' + expected))
}

/// MRZ：TD3（两行各 44 字符的护照）与 TD1（三行各 30 字符的身份证件）的校验位。
fn mrz_valid(value: &str) -> bool {
    let text = value.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim_matches('\n');
    let lines: Vec<Vec<u8>> = text
        .split('\n')
        .map(|line| line.trim_end().to_ascii_uppercase().into_bytes())
        .collect();
    match lines.as_slice() {
        [line1, line2] if line1.len() == 44 && line2.len() == 44 => td3_valid(line2),
        [line1, line2, line3] if line1.len() == 30 && line2.len() == 30 && line3.len() == 30 => {
            td1_valid(line1, line2)
        }
        _ => false,
    }
}

fn td3_valid(line2: &[u8]) -> bool {
    check_mrz_position(line2, 9, 0, 9)
        && check_mrz_position(line2, 19, 13, 19)
        && check_mrz_position(line2, 27, 21, 27)
        && check_mrz_position(line2, 42, 28, 42)
        && {
            let mut composite = Vec::with_capacity(39);
            composite.extend_from_slice(&line2[0..10]);
            composite.extend_from_slice(&line2[13..20]);
            composite.extend_from_slice(&line2[21..43]);
            mrz_check_digit(&composite) == line2[43].checked_sub(b'0')
        }
}

fn td1_valid(line1: &[u8], line2: &[u8]) -> bool {
    check_mrz_position(line1, 14, 5, 14)
        && check_mrz_position(line2, 6, 0, 6)
        && check_mrz_position(line2, 14, 8, 14)
        && {
            let mut composite = Vec::with_capacity(41);
            composite.extend_from_slice(&line1[5..30]);
            composite.extend_from_slice(&line2[0..7]);
            composite.extend_from_slice(&line2[8..15]);
            composite.extend_from_slice(&line2[18..29]);
            mrz_check_digit(&composite) == line2[29].checked_sub(b'0')
        }
}

// ---------------------------------------------------------------------------------------------
// 车辆
// ---------------------------------------------------------------------------------------------

fn plate_valid(value: &str) -> bool {
    let folded: String = value
        .chars()
        .map(|c| match c {
            '\u{3000}' => ' ',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .collect();
    let text = folded.trim().to_ascii_uppercase();
    let chars: Vec<char> = text.chars().collect();
    if !(7..=8).contains(&chars.len()) || !data::province_matches(&chars[0].to_string()) {
        return false;
    }
    if !chars[1].is_ascii_alphabetic() {
        return false;
    }
    let suffix = matches!(
        chars.last(),
        Some('学' | '警' | '挂' | '港' | '澳' | '领' | '使' | '试' | '超')
    );
    let body = if suffix {
        &chars[2..chars.len() - 1]
    } else {
        &chars[2..]
    };
    (4..=6).contains(&body.len())
        && body.iter().all(|c| c.is_ascii_alphanumeric())
        && (suffix || body.len() == 5 || body.len() == 6)
}

fn vin_valid(value: &str) -> bool {
    const WEIGHTS: [u32; 17] = [8, 7, 6, 5, 4, 3, 2, 10, 0, 9, 8, 7, 6, 5, 4, 3, 2];
    let text = value.trim().to_ascii_uppercase();
    let bytes = text.as_bytes();
    if bytes.len() != 17
        || bytes
            .iter()
            .any(|byte| !byte.is_ascii_alphanumeric() || matches!(byte, b'I' | b'O' | b'Q'))
    {
        return false;
    }
    let mut sum = 0u32;
    for (byte, weight) in bytes.iter().zip(WEIGHTS) {
        let value = match byte {
            b'0'..=b'9' => u32::from(byte - b'0'),
            b'A'..=b'H' => u32::from(byte - b'A') + 1,
            b'J'..=b'N' => u32::from(byte - b'J') + 9,
            b'P' => 17,
            b'R'..=b'Z' => u32::from(byte - b'R') + 18,
            _ => return false,
        };
        sum += value * weight;
    }
    let check = sum % 11;
    let expected = if check == 10 {
        b'X'
    } else {
        b'0' + u8::try_from(check).unwrap_or(0)
    };
    bytes[8] == expected
}

// ---------------------------------------------------------------------------------------------
// 金融编码
// ---------------------------------------------------------------------------------------------

fn iban_valid(value: &str) -> bool {
    let text: String = value
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    if !(15..=34).contains(&text.len())
        || !text.as_bytes()[..2].iter().all(u8::is_ascii_uppercase)
        || !text.as_bytes()[2..4].iter().all(u8::is_ascii_digit)
        || !text.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return false;
    }
    let rearranged = format!("{}{}", &text[4..], &text[..4]);
    let mut remainder = 0u32;
    for byte in rearranged.bytes() {
        let value = match byte {
            b'0'..=b'9' => u32::from(byte - b'0'),
            b'A'..=b'Z' => u32::from(byte - b'A') + 10,
            _ => return false,
        };
        remainder = if value >= 10 {
            (remainder * 100 + value) % 97
        } else {
            (remainder * 10 + value) % 97
        };
    }
    remainder == 1
}

const BASE58_ALPHABET: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

fn base58check_valid(value: &str) -> bool {
    let text = value.trim();
    if text.is_empty() || text.len() > 128 {
        return false;
    }
    let mut bytes: Vec<u8> = Vec::new();
    for byte in text.bytes() {
        let Some(digit) = BASE58_ALPHABET
            .iter()
            .position(|candidate| *candidate == byte)
        else {
            return false;
        };
        let mut carry = u32::try_from(digit).unwrap_or(0);
        for existing in bytes.iter_mut().rev() {
            let current = u32::from(*existing) * 58 + carry;
            *existing = u8::try_from(current & 0xFF).unwrap_or(0);
            carry = current >> 8;
        }
        while carry > 0 {
            bytes.insert(0, u8::try_from(carry & 0xFF).unwrap_or(0));
            carry >>= 8;
        }
    }
    let leading_zeros = text.bytes().take_while(|byte| *byte == b'1').count();
    let mut decoded = vec![0u8; leading_zeros];
    decoded.extend_from_slice(&bytes);
    if decoded.len() < 5 {
        return false;
    }
    let (payload, checksum) = decoded.split_at(decoded.len() - 4);
    let first = Sha256::digest(payload);
    let second = Sha256::digest(first);
    second[..4] == *checksum
}

const BECH32_CHARSET: &[u8] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const BECH32_GENERATOR: [u32; 5] = [
    0x3b6a_57b2,
    0x2650_8e6d,
    0x1ea1_19fa,
    0x3d42_33dd,
    0x2a14_62b3,
];

fn bech32_valid(value: &str) -> bool {
    let text = value.trim();
    if text.len() < 8 || text.len() > 90 {
        return false;
    }
    let has_lower = text.bytes().any(|byte| byte.is_ascii_lowercase());
    let has_upper = text.bytes().any(|byte| byte.is_ascii_uppercase());
    if has_lower && has_upper {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    let Some(separator) = lower.rfind('1') else {
        return false;
    };
    let (hrp, data) = (&lower[..separator], &lower[separator + 1..]);
    if hrp.is_empty() || data.len() < 6 || !hrp.bytes().all(|byte| (33..=126).contains(&byte)) {
        return false;
    }
    let mut values: Vec<u8> = Vec::with_capacity(hrp.len() * 2 + 1 + data.len());
    values.extend(hrp.bytes().map(|byte| byte >> 5));
    values.push(0);
    values.extend(hrp.bytes().map(|byte| byte & 0x1F));
    for byte in data.bytes() {
        let Some(value) = BECH32_CHARSET
            .iter()
            .position(|candidate| *candidate == byte)
        else {
            return false;
        };
        values.push(u8::try_from(value).unwrap_or(0));
    }
    let checksum = bech32_polymod(&values);
    checksum == 1 || checksum == 0x2bc8_30a3
}

fn bech32_polymod(values: &[u8]) -> u32 {
    let mut checksum = 1u32;
    for value in values {
        let top = checksum >> 25;
        checksum = ((checksum & 0x01FF_FFFF) << 5) ^ u32::from(*value);
        for (index, generator) in BECH32_GENERATOR.iter().enumerate() {
            if (top >> index) & 1 == 1 {
                checksum ^= generator;
            }
        }
    }
    checksum
}

fn eip55_valid(value: &str) -> bool {
    let text = value.trim();
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or("");
    if hex.len() != 40 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return false;
    }
    let letters: Vec<char> = hex.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    if letters.is_empty()
        || letters.iter().all(|c| c.is_ascii_lowercase())
        || letters.iter().all(|c| c.is_ascii_uppercase())
    {
        // 全小写或全大写不表达校验和，按 EIP-55 是合法的地址写法。
        return true;
    }
    let hash = Keccak256::digest(hex.to_ascii_lowercase().as_bytes());
    for (index, ch) in hex.chars().enumerate() {
        if !ch.is_ascii_alphabetic() {
            continue;
        }
        let nibble = (hash[index / 2] >> if index.is_multiple_of(2) { 4 } else { 0 }) & 0x0F;
        let should_be_upper = nibble >= 8;
        if should_be_upper != ch.is_ascii_uppercase() {
            return false;
        }
    }
    true
}

fn bip39_valid(value: &str) -> bool {
    let words: Vec<&str> = value.split_whitespace().collect();
    if !matches!(words.len(), 12 | 15 | 18 | 21 | 24) {
        return false;
    }
    words.iter().all(|word| {
        (3..=8).contains(&word.len()) && word.bytes().all(|byte| byte.is_ascii_lowercase())
    })
}

fn bitlocker_valid(value: &str) -> bool {
    let compact: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    let groups: Vec<&str> = compact.split('-').collect();
    groups.len() == 8
        && groups
            .iter()
            .all(|group| group.len() == 6 && group.bytes().all(|byte| byte.is_ascii_digit()))
}

// ---------------------------------------------------------------------------------------------
// 编号与编码
// ---------------------------------------------------------------------------------------------

fn cve_valid(value: &str) -> bool {
    let text = value.trim().to_ascii_uppercase();
    let Some(rest) = text.strip_prefix("CVE-") else {
        return false;
    };
    let Some((year, number)) = rest.split_once('-') else {
        return false;
    };
    year.len() == 4
        && year.bytes().all(|byte| byte.is_ascii_digit())
        && number.len() >= 4
        && number.bytes().all(|byte| byte.is_ascii_digit())
}

fn purl_valid(value: &str) -> bool {
    let text = value.trim();
    let Some(rest) = text.strip_prefix("pkg:") else {
        return false;
    };
    let rest = rest.split('#').next().unwrap_or(rest);
    let rest = rest.split('?').next().unwrap_or(rest);
    let Some((package_type, name)) = rest.split_once('/') else {
        return false;
    };
    !package_type.is_empty()
        && package_type.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'+' | b'-')
        })
        && !name.is_empty()
        && name.split('/').all(|segment| !segment.is_empty())
}

fn ssh_pubkey_valid(value: &str) -> bool {
    let mut parts = value.split_whitespace();
    let (Some(key_type), Some(blob64)) = (parts.next(), parts.next()) else {
        return false;
    };
    let is_ssh_type = key_type.starts_with("ssh-")
        || key_type.starts_with("ecdsa-")
        || key_type.starts_with("sk-");
    is_ssh_type && decode_base64_loose(blob64).is_some_and(|blob| !blob.is_empty())
}

fn spki_valid(value: &str) -> bool {
    let text = value.trim();
    let body = if text.contains("-----BEGIN") {
        let Some(begin) = text.find("-----BEGIN") else {
            return false;
        };
        let after_begin = &text[begin + "-----BEGIN".len()..];
        let Some(label_end) = after_begin.find("-----") else {
            return false;
        };
        let rest = &after_begin[label_end + "-----".len()..];
        let Some(end) = rest.find("-----END") else {
            return false;
        };
        &rest[..end]
    } else {
        text
    };
    decode_base64_loose(body).is_some_and(|der| !der.is_empty())
}

fn jwt_valid(value: &str) -> bool {
    let text = value.trim();
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 3 || parts[0].is_empty() || parts[1].is_empty() {
        return false;
    }
    let Some(header) = decode_base64url(parts[0]) else {
        return false;
    };
    if header.is_empty() || header.len() > 1024 {
        return false;
    }
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&header) else {
        return false;
    };
    if !json.is_object() || json.get("alg").is_none() {
        return false;
    }
    if decode_base64url(parts[1]).is_none() {
        return false;
    }
    parts[2].is_empty() || decode_base64url(parts[2]).is_some()
}

fn uuid_valid(value: &str) -> bool {
    let text = value.trim();
    let text = text
        .strip_prefix("urn:uuid:")
        .or_else(|| text.strip_prefix("URN:UUID:"))
        .unwrap_or(text);
    let compact: String = text.chars().filter(|c| *c != '-').collect();
    if compact.len() != 32 || !compact.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return false;
    }
    text.len() == 32
        || (text.len() == 36
            && text.as_bytes()[8] == b'-'
            && text.as_bytes()[13] == b'-'
            && text.as_bytes()[18] == b'-'
            && text.as_bytes()[23] == b'-')
}

fn base32_valid(value: &str) -> bool {
    let text = value.trim().to_ascii_uppercase();
    let body = text.trim_end_matches('=');
    let padding = text.len() - body.len();
    if body.is_empty()
        || padding > 6
        || !body
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || (b'2'..=b'7').contains(&byte))
    {
        return false;
    }
    if padding > 0 {
        text.len().is_multiple_of(8)
    } else {
        !matches!(body.len() % 8, 1 | 3 | 6)
    }
}

fn base64_valid(value: &str) -> bool {
    let text = value.trim();
    let body = text.trim_end_matches('=');
    let padding = text.len() - body.len();
    if body.is_empty() || padding > 2 {
        return false;
    }
    if !body
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
    {
        return false;
    }
    if padding > 0 {
        text.len().is_multiple_of(4)
    } else {
        body.len() % 4 != 1
    }
}

fn admin_division_valid(value: &str) -> bool {
    let text = value.trim();
    if text.is_empty() {
        return false;
    }
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        return match text.len() {
            2 => data::province_code_exists(text),
            6 => data::province_code_exists(&text[..2]),
            _ => false,
        };
    }
    data::division_starts_with_province(text)
}

/// 平台标识：M1 先按通用形态（字母数字，长度 8–64）；s8-b2 的平台注册表合入后按平台收紧。
fn platform_id_valid(value: &str) -> bool {
    let text = value.trim();
    (8..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

// ---------------------------------------------------------------------------------------------
// base64 辅助
// ---------------------------------------------------------------------------------------------

fn decode_base64_loose(text: &str) -> Option<Vec<u8>> {
    let compact: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if compact.is_empty() {
        return None;
    }
    let padded = match compact.len() % 4 {
        0 => compact,
        2 => format!("{compact}=="),
        3 => format!("{compact}="),
        _ => return None,
    };
    base64::engine::general_purpose::STANDARD
        .decode(&padded)
        .ok()
        .or_else(|| {
            base64::engine::general_purpose::URL_SAFE
                .decode(&padded)
                .ok()
        })
}

fn decode_base64url(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    if body.len() % 4 == 1 {
        return None;
    }
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(body)
        .ok()
}
