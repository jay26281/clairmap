//! JSON 规范化（RFC 8785，JCS）的受限子集，用于审计事件的哈希输入（ADR-0028 第 6 条）。
//!
//! 只支持字符串、安全整数（绝对值不超过 2^53−1）、布尔、null、数组与对象：
//!
//! - 对象键按 UTF-16 码元序排序（不是码点序，也不是 UTF-8 字节序）；
//! - 字符串转义按 RFC 8785 第 3.2.2 节：只转义 `"`、`\` 与 U+0000–U+001F（`\b \t \n \f \r` 用短形式，
//!   其余写 `\u00xx` 小写十六进制），其他字符（含 U+007F、U+2028）原样输出；
//! - 输出没有空白；
//! - 审计事件的入口 [`canonicalize`] 遇到浮点数或超出安全整数范围的整数返回错误：审计事件里不会出现它们，
//!   ECMAScript 数字格式化因此不需要实现。
//!
//! 规则包签名的载荷里有 `Rule.confidence` 与 `ContextBoost.weight` 两个小数（契约里是 `f64`），用
//! [`canonicalize_with_floats`]：数字按 RFC 8785 第 3.2.2.3 节（ECMAScript 的 Number 序列化）输出，
//! 由 `ryu-js` 实现；NaN 与无穷大拒绝。整数照旧按十进制输出，安全整数范围照旧检查（裁决 V10）。
//!
//! 不引入外部 JCS 库：子集很小，并有 RFC 8785 的键排序、转义与数字示例作测试（见本文件的测试）。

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
    /// 数字不是有限值（NaN 或无穷大；只有允许小数的入口会遇到）。
    NonFinite,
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
            Self::NonFinite => "数字不是有限值",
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

/// 把 JSON 值规范化为 JCS 文本：审计事件的入口，**不允许浮点数**。
pub(crate) fn canonicalize(value: &Value) -> Result<String, JcsError> {
    write(value, NumberFormat::IntegersOnly)
}

/// 同 [`canonicalize`]，但允许有限的浮点数，按 RFC 8785 第 3.2.2.3 节（ECMAScript 的 Number 序列化）输出。
/// 只有规则包的签名载荷用它（裁决 V10）；审计事件仍然用 [`canonicalize`]。
pub(crate) fn canonicalize_with_floats(value: &Value) -> Result<String, JcsError> {
    write(value, NumberFormat::AllowFiniteFloats)
}

/// 数字的输出方式。
#[derive(Clone, Copy, PartialEq, Eq)]
enum NumberFormat {
    /// 只允许整数（审计事件）。
    IntegersOnly,
    /// 允许有限的浮点数（规则包签名载荷）。
    AllowFiniteFloats,
}

fn write(value: &Value, numbers: NumberFormat) -> Result<String, JcsError> {
    let mut out = String::new();
    write_value(&mut out, value, 0, numbers)?;
    Ok(out)
}

fn write_value(
    out: &mut String,
    value: &Value,
    depth: usize,
    numbers: NumberFormat,
) -> Result<(), JcsError> {
    if depth > MAX_DEPTH {
        return Err(JcsError::TooDeep);
    }
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => {
            if number.is_f64() {
                if numbers == NumberFormat::IntegersOnly {
                    return Err(JcsError::Float);
                }
                let Some(float) = number.as_f64() else {
                    return Err(JcsError::IntegerOutOfRange);
                };
                if !float.is_finite() {
                    return Err(JcsError::NonFinite);
                }
                // RFC 8785 第 3.2.2.3 节：ECMAScript 的 Number 序列化（1.0 → "1"、1e21 → "1e+21"）。
                let mut buffer = ryu_js::Buffer::new();
                out.push_str(buffer.format_finite(float));
                return Ok(());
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
                write_value(out, item, depth + 1, numbers)?;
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
                write_value(out, &map[key.as_str()], depth + 1, numbers)?;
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

    /// RFC 8785 附录 B 的数字样例：规则包签名载荷的浮点输出按 ECMAScript 的 Number 序列化（裁决 V10）。
    // REQ: EXT-005
    #[test]
    fn ext_005_jcs_floats_follow_rfc_8785_appendix_b() {
        let cases: &[(u64, &str)] = &[
            (0x0000_0000_0000_0000, "0"),
            (0x8000_0000_0000_0000, "0"),
            (0x0000_0000_0000_0001, "5e-324"),
            (0x8000_0000_0000_0001, "-5e-324"),
            (0x7fef_ffff_ffff_ffff, "1.7976931348623157e+308"),
            (0xffef_ffff_ffff_ffff, "-1.7976931348623157e+308"),
            (0x4340_0000_0000_0000, "9007199254740992"),
            (0xc340_0000_0000_0000, "-9007199254740992"),
            (0x4430_0000_0000_0000, "295147905179352830000"),
            (0x44b5_2d02_c7e1_4af5, "9.999999999999997e+22"),
            (0x44b5_2d02_c7e1_4af6, "1e+23"),
            (0x44b5_2d02_c7e1_4af7, "1.0000000000000001e+23"),
            (0x444b_1ae4_d6e2_ef4e, "999999999999999700000"),
            (0x444b_1ae4_d6e2_ef4f, "999999999999999900000"),
            (0x444b_1ae4_d6e2_ef50, "1e+21"),
            (0x3eb0_c6f7_a0b5_ed8c, "9.999999999999997e-7"),
            (0x3eb0_c6f7_a0b5_ed8d, "0.000001"),
            (0x41b3_de43_5555_5553, "333333333.3333332"),
            (0x41b3_de43_5555_5554, "333333333.33333325"),
            (0x41b3_de43_5555_5555, "333333333.3333333"),
            (0x41b3_de43_5555_5556, "333333333.3333334"),
            (0x41b3_de43_5555_5557, "333333333.33333343"),
            (0xbecb_f647_612f_3696, "-0.0000033333333333333333"),
            (0x4314_3ff3_c1cb_0959, "1424953923781206.2"),
        ];
        for (bits, expected) in cases {
            let value = json!(f64::from_bits(*bits));
            assert_eq!(
                canonicalize_with_floats(&value).expect("规范化"),
                *expected,
                "0x{bits:016x}"
            );
        }
        // 1.0 按 ECMAScript 输出成 "1"；-0 输出成 "0"；对象里的其它字段照常。
        assert_eq!(
            canonicalize_with_floats(&json!({ "confidence": 1.0, "weight": -0.0 })).unwrap(),
            r#"{"confidence":1,"weight":0}"#
        );
        assert_eq!(
            canonicalize_with_floats(&json!({ "confidence": 0.8 })).unwrap(),
            r#"{"confidence":0.8}"#
        );
        // 整数仍按原样输出，安全整数范围照旧检查。
        assert_eq!(
            canonicalize_with_floats(&json!([0, -42, 9_007_199_254_740_991_u64])).unwrap(),
            "[0,-42,9007199254740991]"
        );
        assert_eq!(
            canonicalize_with_floats(&json!(9_007_199_254_740_992_u64)),
            Err(JcsError::IntegerOutOfRange)
        );
        // 审计事件的入口仍然拒绝浮点。
        assert_eq!(
            canonicalize(&json!({ "confidence": 0.8 })),
            Err(JcsError::Float)
        );
        // serde_json 的 Number 放不下 NaN 与无穷大（`Number::from_f64` 返回 None），解析入口也不接受它们：
        // 非有限值不会进到 Value，NonFinite 只是纵深防御。
        assert!(serde_json::Number::from_f64(f64::NAN).is_none());
        assert!(serde_json::Number::from_f64(f64::INFINITY).is_none());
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
