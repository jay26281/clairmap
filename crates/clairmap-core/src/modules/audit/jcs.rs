//! JSON 规范化（RFC 8785，JCS）的受限子集，用于审计事件的哈希输入（ADR-0028 第 6 条）。
//!
//! 只支持字符串、安全整数（绝对值不超过 2^53−1）、布尔、null、数组与对象：
//!
//! - 对象键按 UTF-16 码元序排序（不是码点序，也不是 UTF-8 字节序）；
//! - 字符串转义按 RFC 8785 第 3.2.2 节：只转义 `"`、`\` 与 U+0000–U+001F（`\b \t \n \f \r` 用短形式，
//!   其余写 `\u00xx` 小写十六进制），其他字符（含 U+007F、U+2028）原样输出；
//! - 输出没有空白；
//! - 遇到浮点数或超出安全整数范围的整数返回错误：审计事件里不会出现它们，ECMAScript 数字格式化因此不需要实现。
//!
//! 不引入外部 JCS 库：子集很小，并有 RFC 8785 的键排序与转义示例作测试（见本文件的测试）。

use std::fmt;

use serde_json::Value;

use crate::infra::db::MAX_SAFE_INTEGER;

/// 嵌套深度上限，防止恶意输入造成栈溢出。
const MAX_DEPTH: usize = 32;

/// 规范化失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JcsError {
    /// 出现浮点数。
    Float,
    /// 整数的绝对值超过 2^53−1。
    IntegerOutOfRange,
    /// 嵌套太深。
    TooDeep,
}

impl JcsError {
    /// 写死的原因文字，可以放进审计错误。
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Float => "事件中不允许出现浮点数",
            Self::IntegerOutOfRange => "整数超出 IEEE-754 安全整数范围",
            Self::TooDeep => "事件嵌套过深",
        }
    }
}

impl fmt::Display for JcsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason())
    }
}

impl std::error::Error for JcsError {}

/// 把 JSON 值规范化为 JCS 文本。
pub(crate) fn canonicalize(value: &Value) -> Result<String, JcsError> {
    let mut out = String::new();
    write_value(&mut out, value, 0)?;
    Ok(out)
}

fn write_value(out: &mut String, value: &Value, depth: usize) -> Result<(), JcsError> {
    if depth > MAX_DEPTH {
        return Err(JcsError::TooDeep);
    }
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => {
            if number.is_f64() {
                return Err(JcsError::Float);
            }
            if let Some(unsigned) = number.as_u64() {
                if unsigned > MAX_SAFE_INTEGER {
                    return Err(JcsError::IntegerOutOfRange);
                }
                out.push_str(&unsigned.to_string());
            } else if let Some(signed) = number.as_i64() {
                if signed.unsigned_abs() > MAX_SAFE_INTEGER {
                    return Err(JcsError::IntegerOutOfRange);
                }
                out.push_str(&signed.to_string());
            } else {
                return Err(JcsError::IntegerOutOfRange);
            }
        }
        Value::String(text) => write_string(out, text),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(out, item, depth + 1)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(out, key);
                out.push(':');
                write_value(out, &map[key.as_str()], depth + 1)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{000c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if u32::from(c) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn log_002_jcs_sorts_keys_by_utf16_code_units() {
        // RFC 8785 第 3.2.3 节的示例：U+20AC、U+000D、U+FB33、U+0031、U+1F600、U+0080、U+00F6。
        let mut map = serde_json::Map::new();
        for (key, label) in [
            ("\u{20ac}", "Euro Sign"),
            ("\r", "Carriage Return"),
            ("\u{fb33}", "Hebrew Letter Dalet With Dagesh"),
            ("1", "One"),
            ("\u{1f600}", "Emoji: Grinning Face"),
            ("\u{0080}", "Control"),
            ("\u{00f6}", "Latin Small Letter O With Diaeresis"),
        ] {
            map.insert(key.to_string(), json!(label));
        }
        let text = canonicalize(&Value::Object(map)).expect("规范化");
        assert_eq!(
            text,
            "{\"\\r\":\"Carriage Return\",\"1\":\"One\",\"\u{0080}\":\"Control\",\
             \"\u{00f6}\":\"Latin Small Letter O With Diaeresis\",\"\u{20ac}\":\"Euro Sign\",\
             \"\u{1f600}\":\"Emoji: Grinning Face\",\"\u{fb33}\":\"Hebrew Letter Dalet With Dagesh\"}"
        );
        // 按码点排序会把 U+1F600 排到 U+FB33 之后，这是常见的错误实现；这里 U+1F600（代理对 D83D DE00）在前。
        let emoji_at = text.find('\u{1f600}').expect("有表情");
        let dalet_at = text.find('\u{fb33}').expect("有希伯来字母");
        assert!(emoji_at < dalet_at);
    }

    #[test]
    fn log_002_jcs_sorts_nested_objects_and_keeps_array_order() {
        let value = json!({ "b": [3, 1, 2], "a": { "z": 1, "y": { "d": null, "c": true } } });
        assert_eq!(
            canonicalize(&value).unwrap(),
            r#"{"a":{"y":{"c":true,"d":null},"z":1},"b":[3,1,2]}"#
        );
    }

    #[test]
    fn log_002_jcs_string_escaping_follows_rfc_8785() {
        // RFC 8785 第 3.2.2 节的示例：€ $ U+000F LF A ' B " \ \ " /
        let sample = "\u{20ac}$\u{000f}\nA'B\"\\\\\"/";
        assert_eq!(
            canonicalize(&json!(sample)).unwrap(),
            "\"\u{20ac}$\\u000f\\nA'B\\\"\\\\\\\\\\\"/\""
        );
        // 其余控制字符：短形式与 \u00xx 小写十六进制
        assert_eq!(
            canonicalize(&json!("\u{0008}\t\n\u{000c}\r\u{0000}\u{001f}")).unwrap(),
            "\"\\b\\t\\n\\f\\r\\u0000\\u001f\""
        );
        // 不转义的字符：DEL、U+2028、斜杠、中文
        assert_eq!(
            canonicalize(&json!("\u{007f}\u{2028}/中文")).unwrap(),
            "\"\u{007f}\u{2028}/中文\""
        );
    }

    #[test]
    fn log_002_jcs_integers_and_scalars() {
        assert_eq!(canonicalize(&json!(0)).unwrap(), "0");
        assert_eq!(canonicalize(&json!(-0)).unwrap(), "0");
        assert_eq!(canonicalize(&json!(-42)).unwrap(), "-42");
        assert_eq!(
            canonicalize(&json!(9_007_199_254_740_991_u64)).unwrap(),
            "9007199254740991"
        );
        assert_eq!(
            canonicalize(&json!(-9_007_199_254_740_991_i64)).unwrap(),
            "-9007199254740991"
        );
        assert_eq!(canonicalize(&json!(null)).unwrap(), "null");
        assert_eq!(canonicalize(&json!([true, false])).unwrap(), "[true,false]");
        assert_eq!(canonicalize(&json!({})).unwrap(), "{}");
        assert_eq!(canonicalize(&json!([])).unwrap(), "[]");
    }

    #[test]
    fn log_002_jcs_rejects_floats_and_unsafe_integers() {
        assert_eq!(canonicalize(&json!(1.5)), Err(JcsError::Float));
        assert_eq!(canonicalize(&json!(1.0)), Err(JcsError::Float));
        assert_eq!(canonicalize(&json!({ "x": [0.1] })), Err(JcsError::Float));
        assert_eq!(
            canonicalize(&json!(9_007_199_254_740_992_u64)),
            Err(JcsError::IntegerOutOfRange)
        );
        assert_eq!(
            canonicalize(&json!(-9_007_199_254_740_992_i64)),
            Err(JcsError::IntegerOutOfRange)
        );
        assert_eq!(
            canonicalize(&json!(u64::MAX)),
            Err(JcsError::IntegerOutOfRange)
        );
        assert_eq!(
            canonicalize(&json!(i64::MIN)),
            Err(JcsError::IntegerOutOfRange)
        );
        // 从文本解析出来的 1e2 也是浮点
        let parsed: Value = serde_json::from_str("[1e2]").unwrap();
        assert_eq!(canonicalize(&parsed), Err(JcsError::Float));
    }

    #[test]
    fn log_002_jcs_limits_nesting() {
        let mut deep = json!(1);
        for _ in 0..(MAX_DEPTH + 2) {
            deep = json!([deep]);
        }
        assert_eq!(canonicalize(&deep), Err(JcsError::TooDeep));
        let mut ok = json!(1);
        for _ in 0..8 {
            ok = json!([ok]);
        }
        assert!(canonicalize(&ok).is_ok());
    }

    #[test]
    fn log_002_jcs_output_has_no_whitespace_and_is_stable() {
        let a = json!({ "b": 1, "a": "x y" });
        let mut b = serde_json::Map::new();
        b.insert("a".to_string(), json!("x y"));
        b.insert("b".to_string(), json!(1));
        assert_eq!(
            canonicalize(&a).unwrap(),
            canonicalize(&Value::Object(b)).unwrap()
        );
        assert_eq!(canonicalize(&a).unwrap(), r#"{"a":"x y","b":1}"#);
    }
}
