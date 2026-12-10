//! `llm_` 表的 SQL（私有子模块）：全局库的模型配置（[`global`]）与项目库的队列、调用记录、候选（[`project`]）。
//! 只放 SQL 与行的转换；规则在上层。

pub(super) mod dispatch;
pub(crate) mod global;
pub(crate) mod project;

use crate::infra::db::{enum_text, parse_enum};

/// 枚举 → 列里的文本。
pub(crate) fn text<T: serde::Serialize>(value: &T) -> String {
    enum_text(value).unwrap_or_default()
}

/// 列里的文本 → 枚举。
pub(crate) fn from_text<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    parse_enum(text)
}
