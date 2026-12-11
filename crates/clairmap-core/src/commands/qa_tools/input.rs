//! 工具参数来自模型，必须在反序列化丢掉对象重复键之前检查。

use std::fmt;

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use super::{CommandError, invalid_input};

const MAX_BYTES: usize = 16 * 1024;
const MAX_DEPTH: u8 = 12;

pub(super) fn strict_object(raw: &[u8]) -> Result<Map<String, Value>, CommandError> {
    bounded_object(raw, MAX_BYTES)
}

pub(in crate::commands) fn bounded_object(
    raw: &[u8],
    max_bytes: usize,
) -> Result<Map<String, Value>, CommandError> {
    if raw.len() > max_bytes {
        return Err(invalid_input());
    }
    let mut input = serde_json::Deserializer::from_slice(raw);
    let value = Node(0)
        .deserialize(&mut input)
        .map_err(|_| invalid_input())?;
    input.end().map_err(|_| invalid_input())?;
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(invalid_input()),
    }
}

struct Node(u8);

impl<'de> DeserializeSeed<'de> for Node {
    type Value = Value;

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        if self.0 > MAX_DEPTH {
            return Err(de::Error::custom("depth"));
        }
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Node {
    type Value = Value;

    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("JSON 值")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = input.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(de::Error::custom("duplicate"));
            }
            object.insert(key, input.next_value_seed(Node(self.0 + 1))?);
        }
        Ok(Value::Object(object))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = input.next_element_seed(Node(self.0 + 1))? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| de::Error::custom("number"))
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
}

pub(super) fn matches(schema: &Value, value: &Value) -> bool {
    check(schema, schema, value, 0)
}

fn check(root: &Value, schema: &Value, value: &Value, depth: u8) -> bool {
    if depth > 32 {
        return false;
    }
    let Some(object) = schema.as_object() else {
        return schema.as_bool() == Some(true);
    };
    let sub = |schema: &Value, value: &Value| check(root, schema, value, depth + 1);
    object.iter().all(|(name, rule)| match name.as_str() {
        "$ref" => rule
            .as_str()
            .and_then(|path| root.pointer(path.strip_prefix('#')?))
            .is_some_and(|target| sub(target, value)),
        "type" => rule.as_array().map_or_else(
            || kind(rule, value),
            |kinds| kinds.iter().any(|rule| kind(rule, value)),
        ),
        "const" => rule == value,
        "enum" => rule.as_array().is_some_and(|items| items.contains(value)),
        "allOf" => rule
            .as_array()
            .is_some_and(|items| items.iter().all(|item| sub(item, value))),
        "anyOf" => rule
            .as_array()
            .is_some_and(|items| items.iter().any(|item| sub(item, value))),
        "oneOf" => rule
            .as_array()
            .is_some_and(|items| items.iter().filter(|item| sub(item, value)).count() == 1),
        "not" => !sub(rule, value),
        "required" => value.as_object().is_none_or(|fields| {
            rule.as_array().is_some_and(|required| {
                required
                    .iter()
                    .all(|name| name.as_str().is_some_and(|name| fields.contains_key(name)))
            })
        }),
        "properties" => value.as_object().is_none_or(|fields| {
            fields
                .iter()
                .all(|(key, value)| rule.get(key).is_none_or(|schema| sub(schema, value)))
        }),
        "additionalProperties" => value.as_object().is_none_or(|fields| {
            fields
                .iter()
                .all(|(key, value)| schema["properties"].get(key).is_some() || sub(rule, value))
        }),
        "items" => value
            .as_array()
            .is_none_or(|items| items.iter().all(|value| sub(rule, value))),
        "minItems" => value
            .as_array()
            .is_none_or(|items| limit(items.len(), rule, true)),
        "maxItems" => value
            .as_array()
            .is_none_or(|items| limit(items.len(), rule, false)),
        "minLength" => value
            .as_str()
            .is_none_or(|text| limit(text.chars().count(), rule, true)),
        "maxLength" => value
            .as_str()
            .is_none_or(|text| limit(text.chars().count(), rule, false)),
        "minimum" => value
            .as_f64()
            .is_none_or(|n| rule.as_f64().is_some_and(|min| n >= min)),
        "maximum" => value
            .as_f64()
            .is_none_or(|n| rule.as_f64().is_some_and(|max| n <= max)),
        "title" | "description" | "$schema" | "$id" | "$defs" | "default" | "format"
        | "x-untrusted" => true,
        _ => false,
    })
}

fn limit(count: usize, rule: &Value, min: bool) -> bool {
    rule.as_u64().is_some_and(|bound| {
        if min {
            count as u64 >= bound
        } else {
            count as u64 <= bound
        }
    })
}

fn kind(rule: &Value, value: &Value) -> bool {
    match rule.as_str() {
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        Some("string") => value.is_string(),
        Some("integer") => value.is_i64() || value.is_u64(),
        Some("number") => value.is_number(),
        Some("boolean") => value.is_boolean(),
        Some("null") => value.is_null(),
        _ => false,
    }
}
