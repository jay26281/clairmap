//! 审计事件的 `detail` 与 `target` 的构造与校验（ADR-0028 第 5 条、LOG-004）。
//!
//! `detail` 只能装计数、ID、枚举、哈希，不得含名称或明文。这里用类型把它压到最小：
//! 键与枚举值必须是 `&'static str`（编译期常量，不可能是用户数据），数值是 `u64`（不超过 2^53−1），
//! ID 与哈希按字符集校验。带空格、中文、`@`、`\` 的文本（公司名、文件名、口令）进不来。
//! 校验失败不会 panic：错误在追加审计事件时暴露，使该操作整体失败（LOG-003）。
//! 能通过校验的字符串仍可能是敏感词（例如把口令当 ID 传入），所以调用方只应传 ID 与哈希。

use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// IEEE-754 双精度能精确表示的最大整数：JCS 只接受这个范围内的整数（ADR-0028 第 6 条）。
pub(crate) const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// ID 与哈希的最大长度。
const TOKEN_MAX_LEN: usize = 128;
/// base64 文本（检查点签名）的最大长度。
const BASE64_MAX_LEN: usize = 256;
/// 键与枚举值的最大长度。
const NAME_MAX_LEN: usize = 64;

/// 文本是否可以作为审计事件里的 ID：1 至 128 个字符，只含字母、数字与 `. _ - :`。
pub(crate) fn is_safe_token(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= TOKEN_MAX_LEN
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
}

/// 文本是否是小写十六进制的哈希：偶数个字符，16 至 128 个。
fn is_hex_hash(text: &str) -> bool {
    (16..=TOKEN_MAX_LEN).contains(&text.len())
        && text.len().is_multiple_of(2)
        && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_base64(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= BASE64_MAX_LEN
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'))
}

/// 键与枚举值：小写字母、数字、下划线。
fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= NAME_MAX_LEN
        && text
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

/// `detail` 或 `target` 不合规。只含写死的键名，不含被拒绝的值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DetailError {
    /// 键名不合规。
    InvalidKey,
    /// 某个值不合规（字符集或长度）。
    InvalidValue { key: &'static str },
    /// 同一个键出现两次。
    DuplicateKey { key: &'static str },
    /// 计数超过 2^53−1。
    CountTooLarge { key: &'static str },
    /// 事件的 `target` 不是合规的 ID。
    InvalidTarget,
}

impl fmt::Display for DetailError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidKey => f.write_str("detail 的键名不合规"),
            Self::InvalidValue { key } => {
                write!(f, "detail.{key} 的值不合规（只允许 ID、哈希与枚举）")
            }
            Self::DuplicateKey { key } => write!(f, "detail.{key} 重复"),
            Self::CountTooLarge { key } => write!(f, "detail.{key} 超过 2^53-1"),
            Self::InvalidTarget => f.write_str("target 不是合规的 ID（不得写名称或内容）"),
        }
    }
}

impl std::error::Error for DetailError {}

/// 审计事件的补充信息：键值对，值只能是计数、布尔、枚举、ID、哈希。
///
/// 构造器链式调用；任何一步不合规，错误被记住，在 [`AuditDetail::into_value`] 时返回。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AuditDetail {
    fields: BTreeMap<&'static str, Value>,
    error: Option<DetailError>,
}

impl Default for AuditDetail {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditDetail {
    /// 空的 detail。
    pub(crate) fn new() -> Self {
        Self {
            fields: BTreeMap::new(),
            error: None,
        }
    }

    fn put(mut self, key: &'static str, value: Result<Value, DetailError>) -> Self {
        if self.error.is_some() {
            return self;
        }
        if !is_name(key) {
            self.error = Some(DetailError::InvalidKey);
            return self;
        }
        match value {
            Err(err) => self.error = Some(err),
            Ok(value) => {
                if self.fields.insert(key, value).is_some() {
                    self.error = Some(DetailError::DuplicateKey { key });
                }
            }
        }
        self
    }

    /// 计数（文件数、事件数、版本号等）。
    pub(crate) fn count(self, key: &'static str, value: u64) -> Self {
        let value = if value <= MAX_SAFE_INTEGER {
            Ok(Value::from(value))
        } else {
            Err(DetailError::CountTooLarge { key })
        };
        self.put(key, value)
    }

    /// 布尔。
    pub(crate) fn flag(self, key: &'static str, value: bool) -> Self {
        self.put(key, Ok(Value::Bool(value)))
    }

    /// 枚举值：写死的小写标识，如 `"begin"`、`"folder"`。
    pub(crate) fn label(self, key: &'static str, value: &'static str) -> Self {
        let value = if is_name(value) {
            Ok(Value::String(value.to_string()))
        } else {
            Err(DetailError::InvalidValue { key })
        };
        self.put(key, value)
    }

    /// 仅写入固定的迁移结论，不接收任何项目文本。
    pub(crate) fn model_dictionary_evidence_incomplete(self) -> Self {
        self.put(
            "model_dictionary_notice",
            Ok(Value::from(
                clairmap_contracts::llm_cmd::MODEL_DICTIONARY_EVIDENCE_INCOMPLETE,
            )),
        )
    }

    /// ID：UUID、确定性 ID、密钥 ID 等，字符集 `[A-Za-z0-9._:-]`，最长 128。
    pub(crate) fn id(self, key: &'static str, value: &str) -> Self {
        let value = if is_safe_token(value) {
            Ok(Value::String(value.to_string()))
        } else {
            Err(DetailError::InvalidValue { key })
        };
        self.put(key, value)
    }

    /// 签名操作的 ID 清单。每项沿用单个 ID 的安全字符集。
    pub(crate) fn ids(self, key: &'static str, values: impl AsRef<[String]>) -> Self {
        let values = values.as_ref();
        let value = if values.len() <= 1000 && values.iter().all(|id| is_safe_token(id)) {
            Ok(Value::Array(
                values.iter().cloned().map(Value::String).collect(),
            ))
        } else {
            Err(DetailError::InvalidValue { key })
        };
        self.put(key, value)
    }

    /// 固定字段名的计数对象，用于记录查询筛选形态。
    pub(crate) fn counts(self, key: &'static str, counts: &[(&'static str, usize)]) -> Self {
        let mut fields = Map::new();
        for &(name, count) in counts {
            if !is_name(name)
                || count as u64 > MAX_SAFE_INTEGER
                || fields.insert(name.into(), Value::from(count)).is_some()
            {
                return self.put(key, Err(DetailError::InvalidValue { key }));
            }
        }
        self.put(key, Ok(Value::Object(fields)))
    }

    /// 哈希：小写十六进制，16 至 128 个字符（检查点的 `key_id`，即签名公钥的 SHA-256 指纹，用它）。
    pub(crate) fn hash(self, key: &'static str, value: &str) -> Self {
        let value = if is_hex_hash(value) {
            Ok(Value::String(value.to_string()))
        } else {
            Err(DetailError::InvalidValue { key })
        };
        self.put(key, value)
    }

    /// base64 文本：只用于检查点签名。
    pub(crate) fn base64(self, key: &'static str, value: &str) -> Self {
        let value = if is_base64(value) {
            Ok(Value::String(value.to_string()))
        } else {
            Err(DetailError::InvalidValue { key })
        };
        self.put(key, value)
    }

    /// 并入另一个 detail；键重复算错误。
    pub(crate) fn merge(mut self, other: AuditDetail) -> Self {
        if self.error.is_none() {
            self.error = other.error;
        }
        if self.error.is_some() {
            return self;
        }
        for (key, value) in other.fields {
            if self.fields.insert(key, value).is_some() {
                self.error = Some(DetailError::DuplicateKey { key });
                break;
            }
        }
        self
    }

    /// 校验并取出 JSON 对象；空 detail 返回 `None`（事件里省略 `detail`）。
    pub(crate) fn into_value(self) -> Result<Option<Value>, DetailError> {
        if let Some(err) = self.error {
            return Err(err);
        }
        if self.fields.is_empty() {
            return Ok(None);
        }
        let map: Map<String, Value> = self
            .fields
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect();
        Ok(Some(Value::Object(map)))
    }
}

/// 校验事件的 `target`：必须是合规的 ID。
pub(crate) fn check_target(target: Option<&str>) -> Result<(), DetailError> {
    match target {
        Some(text) if !is_safe_token(text) => Err(DetailError::InvalidTarget),
        _ => Ok(()),
    }
}

/// 把枚举（`Via`、`AuditAction`、`Outcome`）转成它在 JSON 里的文本，如 `project_create`。
pub(crate) fn enum_text<T: Serialize>(value: &T) -> Option<String> {
    match serde_json::to_value(value) {
        Ok(Value::String(text)) => Some(text),
        _ => None,
    }
}

/// 枚举文本转回枚举；不认识的文本返回 `None`。
pub(crate) fn parse_enum<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_value(Value::String(text.to_string())).ok()
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::audit::{AuditAction, Outcome, Via};

    use super::*;

    #[test]
    fn log_004_detail_accepts_counts_ids_hashes_and_labels() {
        let detail = AuditDetail::new()
            .count("files", 12)
            .flag("plaintext", false)
            .label("phase", "begin")
            .id("batch", "0190aaaa-0000-7000-8000-000000000001")
            .ids("tag_ids", vec!["cl_001".into(), "cl_002".into()])
            .hash("manifest", &"ab".repeat(32))
            .base64("signature", "q83vEjRWeJA+/w==")
            .into_value()
            .expect("全部合规")
            .expect("非空");
        assert_eq!(detail["files"], 12);
        assert_eq!(detail["phase"], "begin");
        assert_eq!(detail["plaintext"], false);
        assert_eq!(detail["tag_ids"], serde_json::json!(["cl_001", "cl_002"]));
        assert_eq!(detail.as_object().map(Map::len), Some(7));
        assert_eq!(
            AuditDetail::new()
                .ids("tag_ids", vec!["标签文字".into()])
                .into_value(),
            Err(DetailError::InvalidValue { key: "tag_ids" })
        );
    }

    #[test]
    fn log_004_detail_rejects_names_and_plaintext() {
        for text in [
            "临澜示例科技有限公司",
            "Acme Corp",
            "alice@example.com",
            "C:\\secret\\a.docx",
            "pa$$word",
            "",
            &"a".repeat(129),
        ] {
            let result = AuditDetail::new().id("batch", text).into_value();
            assert_eq!(
                result,
                Err(DetailError::InvalidValue { key: "batch" }),
                "{text:?} 不应被接受"
            );
        }
        assert!(!is_safe_token("含中文"));
        assert!(is_safe_token("0190aaaa-0000-7000-8000-000000000001"));
        assert!(is_safe_token("project:0190aaaa"));
        // 哈希必须是小写十六进制
        assert!(AuditDetail::new().hash("h", "XYZ").into_value().is_err());
        assert!(
            AuditDetail::new()
                .hash("h", &"AB".repeat(32))
                .into_value()
                .is_err()
        );
        // 枚举值必须是小写标识
        assert!(
            AuditDetail::new()
                .label("k", "Has Space")
                .into_value()
                .is_err()
        );
        assert!(
            AuditDetail::new()
                .label("Bad-Key", "ok")
                .into_value()
                .is_err()
        );
    }

    #[test]
    fn log_004_detail_counts_stay_within_the_safe_integer_range() {
        assert!(
            AuditDetail::new()
                .count("n", MAX_SAFE_INTEGER)
                .into_value()
                .is_ok()
        );
        assert_eq!(
            AuditDetail::new()
                .count("n", MAX_SAFE_INTEGER + 1)
                .into_value(),
            Err(DetailError::CountTooLarge { key: "n" })
        );
    }

    #[test]
    fn log_004_detail_reports_first_error_and_duplicates() {
        let result = AuditDetail::new()
            .id("a", "bad value")
            .count("b", 1)
            .into_value();
        assert_eq!(result, Err(DetailError::InvalidValue { key: "a" }));
        let dup = AuditDetail::new().count("n", 1).count("n", 2).into_value();
        assert_eq!(dup, Err(DetailError::DuplicateKey { key: "n" }));
        assert_eq!(AuditDetail::new().into_value(), Ok(None), "空 detail 省略");
    }

    #[test]
    fn log_004_detail_merge_combines_and_rejects_overlap() {
        let merged = AuditDetail::new()
            .count("a", 1)
            .merge(AuditDetail::new().count("b", 2))
            .into_value()
            .unwrap()
            .unwrap();
        assert_eq!(merged["a"], 1);
        assert_eq!(merged["b"], 2);
        let clash = AuditDetail::new()
            .count("a", 1)
            .merge(AuditDetail::new().count("a", 2))
            .into_value();
        assert_eq!(clash, Err(DetailError::DuplicateKey { key: "a" }));
        let bad = AuditDetail::new()
            .merge(AuditDetail::new().id("x", "no good"))
            .into_value();
        assert!(bad.is_err());
    }

    #[test]
    fn log_004_target_must_be_an_id() {
        assert_eq!(check_target(None), Ok(()));
        assert_eq!(
            check_target(Some("0190aaaa-0000-7000-8000-000000000001")),
            Ok(())
        );
        assert_eq!(
            check_target(Some("某某公司")),
            Err(DetailError::InvalidTarget)
        );
        assert_eq!(check_target(Some("")), Err(DetailError::InvalidTarget));
    }

    #[test]
    fn log_001_enum_text_roundtrips() {
        assert_eq!(
            enum_text(&AuditAction::ProjectCreate).as_deref(),
            Some("project_create")
        );
        assert_eq!(enum_text(&Via::Cli).as_deref(), Some("cli"));
        assert_eq!(enum_text(&Outcome::Denied).as_deref(), Some("denied"));
        assert_eq!(parse_enum::<Via>("mcp"), Some(Via::Mcp));
        assert_eq!(parse_enum::<Via>("telepathy"), None);
    }
}
