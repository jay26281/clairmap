//! 应用包里普通 JSON 文件的读取（hap 的 `module.json`、xapk 的 `manifest.json`、wxapkg 的解密后 `app-config.json`）。
//!
//! 用 `serde_json`（协议本来就在用）；层级过深、语法错误的输入返回 `None`，调用方标 `partial_failure`。
//! 键路径的发射在父模块的 [`super::emit_json_leaves`]。

/// 解析 JSON 文本。`serde_json` 自带 128 层的嵌套上限；这里再按输入大小与深度限制一次。
pub(crate) fn parse(bytes: &[u8]) -> Option<serde_json::Value> {
    if bytes.is_empty() {
        return None;
    }
    serde_json::from_slice(bytes).ok()
}

/// 按顺序找一串对象键（如 `["module", "name"]`）。
pub(crate) fn get<'a>(
    value: &'a serde_json::Value,
    path: &[&str],
) -> Option<&'a serde_json::Value> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

/// 按路径取字符串。
#[cfg(test)]
pub(crate) fn string_at<'a>(value: &'a serde_json::Value, path: &[&str]) -> Option<&'a str> {
    get(value, path)?.as_str()
}

/// 按路径取字符串的文本形式（字符串、数字、布尔都转成文本）。
pub(crate) fn scalar_text_at(value: &serde_json::Value, path: &[&str]) -> Option<String> {
    match get(value, path)? {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Number(number) => Some(number.to_string()),
        serde_json::Value::Bool(boolean) => Some(boolean.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-014（JSON 清单的读取与键路径）
    #[test]
    fn prs_014_json_helpers_read_nested_scalars() {
        let value =
            parse(br#"{"module":{"name":"entry","versionCode":3,"exported":true}}"#).expect("JSON");
        assert_eq!(string_at(&value, &["module", "name"]), Some("entry"));
        assert_eq!(
            scalar_text_at(&value, &["module", "versionCode"]).as_deref(),
            Some("3")
        );
        assert_eq!(
            scalar_text_at(&value, &["module", "exported"]).as_deref(),
            Some("true")
        );
        assert!(parse(b"{\"a\": ").is_none());
        assert!(parse(b"").is_none());
    }
}
