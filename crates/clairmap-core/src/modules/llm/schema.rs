//! 本地的 Schema 校验（LLM-003）：模型的输出一律在本地按任务的 JSON Schema 校验，不信任服务端的约束。
//!
//! 只实现任务模板用到的子集：`type`（object、array、string、integer、number、boolean）、`properties`、`required`、
//! `additionalProperties: false`、`items`、`enum`、`minItems` / `maxItems`、`minLength` / `maxLength`、`minimum` / `maximum`。
//! 模板里出现子集之外的关键字是编程错误（测试覆盖）；校验遇到不认识的关键字时按“不合规”处理，不会默默放过。
//!
//! 类型字段的 `enum`（实体、关系、列的类型）由调用方声明为“逐项判定”（[`Validation::item_level_enum`]）：越界的值不让整份输出作废，
//! 而是交给落地校验逐项拒绝并记录原因（LLM-004 要求“模型输出中的确定性格式类与秘密类型的提及被拒绝并记录”）。

use serde_json::Value;

/// 校验选项。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Validation<'a> {
    /// 这些属性名下的 `enum` 违规不算整份输出的错误（逐项判定）。
    pub(crate) item_level_enum: &'a [&'a str],
}

/// 校验错误：路径（如 `/entities/3/text`）与原因分类（不带值本身）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SchemaError {
    pub(crate) path: String,
    pub(crate) reason: &'static str,
}

/// 校验 `value` 是否符合 `schema`。
pub(crate) fn validate(
    schema: &Value,
    value: &Value,
    options: Validation<'_>,
) -> Result<(), SchemaError> {
    check(schema, value, "", None, options)
}

const KNOWN: &[&str] = &[
    "type",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "enum",
    "minItems",
    "maxItems",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "description",
];

fn fail(path: &str, reason: &'static str) -> Result<(), SchemaError> {
    Err(SchemaError {
        path: path.to_string(),
        reason,
    })
}

fn check(
    schema: &Value,
    value: &Value,
    path: &str,
    property: Option<&str>,
    options: Validation<'_>,
) -> Result<(), SchemaError> {
    let Some(schema) = schema.as_object() else {
        return fail(path, "schema_not_object");
    };
    if schema.keys().any(|key| !KNOWN.contains(&key.as_str())) {
        return fail(path, "schema_unknown_keyword");
    }
    if let Some(kind) = schema.get("type").and_then(Value::as_str) {
        let ok = match kind {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "integer" => value.is_i64() || value.is_u64(),
            "number" => value.is_number(),
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            _ => return fail(path, "schema_unknown_type"),
        };
        if !ok {
            return fail(path, "type");
        }
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
        && !property.is_some_and(|name| options.item_level_enum.contains(&name))
    {
        return fail(path, "enum");
    }
    if let Some(text) = value.as_str() {
        let length = text.chars().count() as u64;
        if schema
            .get("minLength")
            .and_then(Value::as_u64)
            .is_some_and(|min| length < min)
        {
            return fail(path, "min_length");
        }
        if schema
            .get("maxLength")
            .and_then(Value::as_u64)
            .is_some_and(|max| length > max)
        {
            return fail(path, "max_length");
        }
    }
    if let Some(number) = value.as_f64() {
        if schema
            .get("minimum")
            .and_then(Value::as_f64)
            .is_some_and(|min| number < min)
        {
            return fail(path, "minimum");
        }
        if schema
            .get("maximum")
            .and_then(Value::as_f64)
            .is_some_and(|max| number > max)
        {
            return fail(path, "maximum");
        }
    }
    if let Some(items) = value.as_array() {
        let count = items.len() as u64;
        if schema
            .get("minItems")
            .and_then(Value::as_u64)
            .is_some_and(|min| count < min)
        {
            return fail(path, "min_items");
        }
        if schema
            .get("maxItems")
            .and_then(Value::as_u64)
            .is_some_and(|max| count > max)
        {
            return fail(path, "max_items");
        }
        if let Some(item_schema) = schema.get("items") {
            for (index, item) in items.iter().enumerate() {
                check(item_schema, item, &format!("{path}/{index}"), None, options)?;
            }
        }
    }
    if let Some(object) = value.as_object() {
        let properties = schema.get("properties").and_then(Value::as_object);
        if let Some(required) = schema.get("required").and_then(Value::as_array) {
            for name in required.iter().filter_map(Value::as_str) {
                if !object.contains_key(name) {
                    return fail(&format!("{path}/{name}"), "required");
                }
            }
        }
        let closed = schema.get("additionalProperties") == Some(&Value::Bool(false));
        for (name, item) in object {
            match properties.and_then(|props| props.get(name)) {
                Some(sub) => check(sub, item, &format!("{path}/{name}"), Some(name), options)?,
                None if closed => return fail(&format!("{path}/{name}"), "additional_property"),
                None => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "items": {
                    "type": "array",
                    "maxItems": 2,
                    "items": {
                        "type": "object",
                        "properties": {
                            "type": {"type": "string", "enum": ["person"]},
                            "text": {"type": "string", "minLength": 1, "maxLength": 4}
                        },
                        "required": ["type", "text"],
                        "additionalProperties": false
                    }
                },
                "n": {"type": "integer", "minimum": 0, "maximum": 3}
            },
            "required": ["items"],
            "additionalProperties": false
        })
    }

    #[test]
    fn llm_003_local_schema_validation() {
        let options = Validation::default();
        assert!(
            validate(
                &schema(),
                &json!({"items": [{"type": "person", "text": "张三"}]}),
                options
            )
            .is_ok()
        );
        let bad = [
            (json!({}), "required"),
            (json!({"items": [], "x": 1}), "additional_property"),
            (
                json!({"items": [{"type": "person", "text": ""}]}),
                "min_length",
            ),
            (
                json!({"items": [{"type": "person", "text": "一二三四五"}]}),
                "max_length",
            ),
            (json!({"items": [{"type": "ip", "text": "a"}]}), "enum"),
            (json!({"items": [1, 2, 3]}), "max_items"),
            (json!({"items": [], "n": 4}), "maximum"),
            (json!({"items": [], "n": 1.5}), "type"),
            (json!({"items": "x"}), "type"),
        ];
        for (value, reason) in bad {
            assert_eq!(
                validate(&schema(), &value, options).unwrap_err().reason,
                reason,
                "{value}"
            );
        }
    }

    #[test]
    fn llm_004_item_level_enum_is_left_to_grounding() {
        let options = Validation {
            item_level_enum: &["type"],
        };
        assert!(
            validate(
                &schema(),
                &json!({"items": [{"type": "credential", "text": "x"}]}),
                options
            )
            .is_ok()
        );
    }

    #[test]
    fn llm_003_unknown_keywords_are_not_silently_accepted() {
        let schema = json!({"type": "string", "pattern": "^a"});
        assert_eq!(
            validate(&schema, &json!("b"), Validation::default())
                .unwrap_err()
                .reason,
            "schema_unknown_keyword"
        );
    }
}
