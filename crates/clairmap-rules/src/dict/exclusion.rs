//! 排除表的条目格式（D97 第 1 点 `kind = exclusion`；由 s8-b2 定格式、s8-b3 填数据并在降噪过滤器里用）。
//!
//! 每条词条用属性说明怎么用：
//!
//! - `type`（必填）：噪声候选的类型，是 [`EntityType`] 的序列化名（如 `ip`、`app_id`、`domain`、`phone`；
//!   安卓包名是 `app_id`）；写的是别的名字时按任意类型算（只告警）；
//! - `mode`：匹配方式，`exact`（缺省，整串相等）、`prefix`（以词条开头）、`suffix`（以词条结尾）、`glob`（`*` 匹配任意字符）；
//! - `verdict`：`suppress`（缺省，压掉不落库）或 `example`（保留、打示例标记）。
//!
//! 其余属性是保留候选时附带的标注（如 `scope = special`），按 `type` 对应的类型查词表。前三个结构属性不查词表。

use clairmap_contracts::ontology::{AttributePair, EntityType};
use clairmap_contracts::rule_cmd::PackIssueCode;

use crate::vocab::Vocab;

/// 排除表的一条。
#[derive(Clone, PartialEq, Eq)]
pub struct ExclusionEntry {
    /// 匹配方式。
    pub mode: ExclusionMode,
    /// 判定。
    pub verdict: ExclusionVerdict,
    /// 候选的类型；`type` 不是实体类型的名字时为空（按任意类型算）。
    pub entity_type: Option<EntityType>,
    /// 词条本身。
    pub key: String,
    /// 保留时附带的标注。
    pub annotations: Vec<AttributePair>,
}

/// 排除表的匹配方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExclusionMode {
    /// 整串相等。
    Exact,
    /// 以词条开头。
    Prefix,
    /// 以词条结尾。
    Suffix,
    /// 通配：`*` 匹配任意字符。
    Glob,
}

/// 排除表的判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExclusionVerdict {
    /// 压掉、不落库。
    Suppress,
    /// 保留、打示例标记。
    Example,
}

const MODES: [(&str, ExclusionMode); 4] = [
    ("exact", ExclusionMode::Exact),
    ("prefix", ExclusionMode::Prefix),
    ("suffix", ExclusionMode::Suffix),
    ("glob", ExclusionMode::Glob),
];
const VERDICTS: [(&str, ExclusionVerdict); 2] = [
    ("suppress", ExclusionVerdict::Suppress),
    ("example", ExclusionVerdict::Example),
];

/// 解析一条排除表词条。结构属性不对是错误（`schema`：缺 `type`；`unknown_attribute_value`：`mode` / `verdict` 的取值）；
/// 标注在词表之外只告警。
pub(crate) fn parse_exclusion_entry(
    key: &str,
    attributes: &[AttributePair],
    vocab: &Vocab,
) -> Result<(ExclusionEntry, Vec<PackIssueCode>), PackIssueCode> {
    let mut entity_type = None;
    let mut mode = ExclusionMode::Exact;
    let mut verdict = ExclusionVerdict::Suppress;
    let mut annotations = Vec::new();
    let mut warnings = Vec::new();
    let mut typed = false;
    for attribute in attributes {
        match attribute.name.as_str() {
            "type" => {
                typed = !attribute.value.trim().is_empty();
                entity_type =
                    serde_json::from_value(serde_json::Value::String(attribute.value.clone())).ok();
            }
            "mode" => {
                mode = MODES
                    .iter()
                    .find(|(name, _)| *name == attribute.value)
                    .map(|(_, mode)| *mode)
                    .ok_or(PackIssueCode::UnknownAttributeValue)?;
            }
            "verdict" => {
                verdict = VERDICTS
                    .iter()
                    .find(|(name, _)| *name == attribute.value)
                    .map(|(_, verdict)| *verdict)
                    .ok_or(PackIssueCode::UnknownAttributeValue)?;
            }
            _ => {
                if let Some(code) =
                    vocab.check_attribute(entity_type, &attribute.name, &attribute.value)
                {
                    warnings.push(code);
                }
                annotations.push(attribute.clone());
            }
        }
    }
    if !typed {
        return Err(PackIssueCode::Schema);
    }
    Ok((
        ExclusionEntry {
            mode,
            verdict,
            entity_type,
            key: key.to_string(),
            annotations,
        },
        warnings,
    ))
}

impl ExclusionEntry {
    /// 候选的原文是否命中这条（不看类型）。
    pub fn matches(&self, value: &str) -> bool {
        match self.mode {
            ExclusionMode::Exact => value == self.key,
            ExclusionMode::Prefix => value.starts_with(self.key.as_str()),
            ExclusionMode::Suffix => value.ends_with(self.key.as_str()),
            ExclusionMode::Glob => self.matches_glob(value, false),
        }
    }

    /// 通配匹配时可按 ASCII 折叠大小写（如域名）。
    pub(crate) fn matches_glob(&self, value: &str, ignore_ascii_case: bool) -> bool {
        glob_match(self.key.as_bytes(), value.as_bytes(), ignore_ascii_case)
    }
}

/// 简化的通配：`*` 匹配任意长度的任意字符，其余字符逐个比较。
fn glob_match(pattern: &[u8], value: &[u8], ignore_ascii_case: bool) -> bool {
    let (mut p, mut v, mut star, mut mark) = (0, 0, None, 0);
    while v < value.len() {
        if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            p += 1;
            mark = v;
        } else if p < pattern.len()
            && (pattern[p] == value[v]
                || (ignore_ascii_case && pattern[p].eq_ignore_ascii_case(&value[v])))
        {
            p += 1;
            v += 1;
        } else if let Some(at) = star {
            p = at + 1;
            mark += 1;
            v = mark;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&byte| byte == b'*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attribute(name: &str, value: &str) -> AttributePair {
        AttributePair {
            name: name.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn exclusion_entries_parse_and_match() {
        let vocab = Vocab::default();
        let (entry, warnings) = parse_exclusion_entry(
            "com.example.",
            &[attribute("type", "app_id"), attribute("mode", "prefix")],
            &vocab,
        )
        .expect("解析");
        assert_eq!(entry.entity_type, Some(EntityType::AppId));
        assert_eq!(entry.mode, ExclusionMode::Prefix);
        assert_eq!(entry.verdict, ExclusionVerdict::Suppress);
        assert!(warnings.is_empty());
        assert!(entry.matches("com.example.app"));
        assert!(!entry.matches("app.example.com"));
        let (entry, _) = parse_exclusion_entry(
            "192.0.2.53",
            &[attribute("type", "ip"), attribute("scope", "special")],
            &vocab,
        )
        .expect("解析");
        assert_eq!(entry.annotations[0].name, "scope");
        let (entry, _) = parse_exclusion_entry(
            "a*b",
            &[
                attribute("type", "x"),
                attribute("verdict", "example"),
                attribute("mode", "glob"),
            ],
            &vocab,
        )
        .expect("解析");
        assert!(
            entry.entity_type.is_none(),
            "不是实体类型的名字时按任意类型算"
        );
        assert!(entry.matches("a-b") && entry.matches("ab") && !entry.matches("a"));
        assert_eq!(entry.verdict, ExclusionVerdict::Example);
        assert_eq!(
            parse_exclusion_entry("x", &[attribute("mode", "exact")], &vocab)
                .err()
                .expect("缺 type"),
            PackIssueCode::Schema,
            "缺 type"
        );
        assert_eq!(
            parse_exclusion_entry(
                "x",
                &[attribute("type", "ip"), attribute("mode", "middle")],
                &vocab
            )
            .err()
            .expect("mode 的取值"),
            PackIssueCode::UnknownAttributeValue
        );
    }
}
