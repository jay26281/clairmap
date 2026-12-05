//! 项目名称与属性的规范化与校验（PRJ-002、PRJ-005；规则全文见 docs/specs/command-api.md 第 10.2 节）。
//!
//! # 名称的两种形态
//!
//! - **展示形式**：用户输入经 [`tidy`] 后保存并显示——去首尾空白，连续的空白（含全角空格、制表符、换行）合并成一个半角空格。
//!   不改全角标点与大小写：“沃尔玛（中国）”原样保留。
//! - **比较键**：[`normalize`]——先把全角字符（U+FF01–U+FF5E 与全角空格 U+3000）转成半角，再 [`tidy`]，最后把 ASCII 字母转小写。
//!   “公司全称 + 项目名称”的唯一性、按名称选择项目、别名去重都用比较键。比较键的算法版本是 [`NORM_VERSION`]，
//!   写在注册表的 `norm_version` 列：公司后缀归一（EXT-007）加入时升版本并重算。
//!
//! # 校验
//!
//! 名称与短文本字段拒绝控制字符与不可见的格式字符（零宽字符、双向文字控制符等：它们可以让两个看起来相同的名称不相等，
//! 或让显示的内容与实际内容不一致）。校验错误只含字段名与写死的原因，不回显输入的值（LOG-004）。

use super::error::ProjectError;

/// 比较键算法的版本。
pub(crate) const NORM_VERSION: i64 = 1;

/// 公司全称、项目名称、英文名称的最大字符数。
const NAME_MAX_CHARS: usize = 200;
/// 别名、标签、项目类型、授权依据的最大字符数。
const SHORT_TEXT_MAX_CHARS: usize = 200;
/// 备注的最大字符数。
const REMARK_MAX_CHARS: usize = 2000;
/// 一个项目的别名、标签个数上限（防止误操作塞入海量数据）。
pub(crate) const LIST_MAX_ITEMS: usize = 100;

/// 全角转半角：U+FF01–U+FF5E 对应 U+0021–U+007E，全角空格 U+3000 对应半角空格。
fn fold_width(c: char) -> char {
    match c {
        '\u{3000}' => ' ',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

/// 展示形式：去首尾空白，连续空白合并成一个半角空格。
pub(crate) fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(c);
    }
    out
}

/// 比较键：全角转半角、去首尾空白、连续空白合一、ASCII 字母转小写。
pub(crate) fn normalize(text: &str) -> String {
    let folded: String = text.chars().map(fold_width).collect();
    tidy(&folded).to_ascii_lowercase()
}

/// 不允许出现在名称里的字符：控制字符，以及终端显示要转义的全部不可见字符（`text::is_unsafe_char`：行与段分隔符、
/// 阿拉伯字母标记、零宽、双向控制、BOM 等）。集合只有 `text` 里的一份，导入的来源说明用同一份（CLI-10）。
fn is_forbidden(c: char) -> bool {
    c.is_control() || crate::text::is_unsafe_char(c)
}

fn invalid(field: &'static str, reason: &'static str) -> ProjectError {
    ProjectError::Invalid { field, reason }
}

/// 校验并整理一个单行文本字段，返回展示形式。空（整理后）报错。
pub(crate) fn single_line(
    field: &'static str,
    text: &str,
    max_chars: usize,
) -> Result<String, ProjectError> {
    let value = tidy(text);
    if value.is_empty() {
        return Err(invalid(field, "不能为空"));
    }
    if value.chars().any(is_forbidden) {
        return Err(invalid(field, "含有控制字符或不可见的格式字符"));
    }
    if value.chars().count() > max_chars {
        return Err(invalid(field, "太长"));
    }
    Ok(value)
}

/// 公司全称、项目名称、英文名称。
pub(crate) fn name(field: &'static str, text: &str) -> Result<String, ProjectError> {
    single_line(field, text, NAME_MAX_CHARS)
}

/// 项目类型、授权依据。
pub(crate) fn short_text(field: &'static str, text: &str) -> Result<String, ProjectError> {
    single_line(field, text, SHORT_TEXT_MAX_CHARS)
}

/// 备注：多行文本，只去首尾空白、统一换行；不合并空白。
pub(crate) fn remark(text: &str) -> Result<String, ProjectError> {
    let value = text.replace("\r\n", "\n").replace('\r', "\n");
    let value = value.trim().to_string();
    if value.is_empty() {
        return Err(invalid("remark", "不能为空"));
    }
    if value
        .chars()
        .any(|c| is_forbidden(c) && c != '\n' && c != '\t')
    {
        return Err(invalid("remark", "含有控制字符或不可见的格式字符"));
    }
    if value.chars().count() > REMARK_MAX_CHARS {
        return Err(invalid("remark", "太长"));
    }
    Ok(value)
}

/// 一个别名：展示形式与比较键。
pub(crate) fn alias(text: &str) -> Result<(String, String), ProjectError> {
    let shown = single_line("alias", text, SHORT_TEXT_MAX_CHARS)?;
    let key = normalize(&shown);
    Ok((shown, key))
}

/// 一个标签：展示形式（标签按展示形式精确匹配，不折叠大小写与全半角）。
pub(crate) fn tag(text: &str) -> Result<String, ProjectError> {
    single_line("tag", text, SHORT_TEXT_MAX_CHARS)
}

// ---------------------------------------------------------------------------------------------
// 统一社会信用代码（GB 32100-2015）
// ---------------------------------------------------------------------------------------------

/// 代码字符集：数字与 I、O、S、V、Z 以外的大写字母，共 31 个，下标即字符的数值。
const USCC_CHARSET: &[u8; 31] = b"0123456789ABCDEFGHJKLMNPQRTUWXY";

/// 前 17 位的加权因子。
const USCC_WEIGHTS: [u32; 17] = [
    1, 3, 9, 27, 19, 26, 16, 17, 20, 29, 25, 13, 8, 24, 10, 30, 28,
];

/// 校验位：`C18 = (31 − (Σ Cᵢ·Wᵢ mod 31)) mod 31` 对应的字符。输入须是 17 个合法字符。
fn uscc_check_char(prefix: &[u8]) -> Option<u8> {
    let mut sum = 0u32;
    for (byte, weight) in prefix.iter().zip(USCC_WEIGHTS) {
        let value = USCC_CHARSET.iter().position(|c| c == byte)?;
        sum += u32::try_from(value).ok()? * weight;
    }
    let index = (31 - sum % 31) % 31;
    USCC_CHARSET.get(usize::try_from(index).ok()?).copied()
}

/// 校验统一社会信用代码：18 位，字符在字符集内，第 18 位是前 17 位的校验位。
/// 接受小写与全角字符（先折叠成半角并转大写），返回大写的 18 位代码。
pub(crate) fn uscc(text: &str) -> Result<String, ProjectError> {
    let folded: String = text.chars().map(fold_width).collect();
    let code = folded.trim().to_ascii_uppercase();
    let bytes = code.as_bytes();
    if bytes.len() != 18 || !code.is_ascii() {
        return Err(invalid("uscc", "必须是 18 位字符"));
    }
    if bytes.iter().any(|byte| !USCC_CHARSET.contains(byte)) {
        return Err(invalid(
            "uscc",
            "含有不允许的字符（只能是数字与除 I、O、S、V、Z 以外的大写字母）",
        ));
    }
    if uscc_check_char(&bytes[..17]) != Some(bytes[17]) {
        return Err(invalid("uscc", "校验位不符"));
    }
    Ok(code)
}

// ---------------------------------------------------------------------------------------------
// 日期
// ---------------------------------------------------------------------------------------------

fn is_leap(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// 校验日期 `YYYY-MM-DD`（公历，1970 年至 9999 年），返回规范文本。
pub(crate) fn date(field: &'static str, text: &str) -> Result<String, ProjectError> {
    let folded: String = text.chars().map(fold_width).collect();
    let value = folded.trim();
    let bytes = value.as_bytes();
    let shape = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit());
    if !shape {
        return Err(invalid(field, "日期格式应为 YYYY-MM-DD"));
    }
    let number = |range: std::ops::Range<usize>| value[range].parse::<u32>().unwrap_or(0);
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    if !(1970..=9999).contains(&year) || day == 0 || day > days_in_month(year, month) {
        return Err(invalid(field, "不是有效的日期"));
    }
    Ok(value.to_string())
}

/// 起止日期的先后：开始不晚于结束（`YYYY-MM-DD` 文本的字典序即日期序）。
pub(crate) fn check_period(start: Option<&str>, end: Option<&str>) -> Result<(), ProjectError> {
    match (start, end) {
        (Some(start), Some(end)) if start > end => Err(invalid("period_end", "不能早于起始日期")),
        _ => Ok(()),
    }
}

/// 名称摘要与清单摘要的域前缀（防止同一个哈希被挪作他用）。
pub(crate) const NAME_DIGEST_DOMAIN: &str = "clairmap/v1/project-name";

#[cfg(test)]
pub(super) fn uscc_with_check_digit_for_tests(prefix17: &str) -> String {
    let check = uscc_check_char(prefix17.as_bytes()).expect("前 17 位都在字符集内");
    format!("{prefix17}{}", char::from(check))
}
