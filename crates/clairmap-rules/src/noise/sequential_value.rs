//! 顺序串、键盘串与短周期重复串形态的密钥 → [`NoiseVerdict::Example`]（EXT-008）。
//!
//! 来源：detect-secrets（Apache-2.0）`detect_secrets/filters/heuristic.py` 的 `is_sequential_string`（字母表、数字、
//! 十六进制、base64 字母表的顺序串），CredSweeper（MIT）`credsweeper/filters/value_pattern_check.py` 的思路（顺序与重复
//! 片段）；按本仓库写法改写，不照搬代码。
//!
//! 文档与测试里的假密钥常是 `ABCDEFGHIJKLMNOPQRST`、`0123456789abcdef0123456789abcdef`、`qwertyuiopasdfghjkl`、
//! `abcdabcdabcdabcd`。判据：整个值（不分大小写）是某条顺序串的连续一段，或是周期不超过 4 的片段重复三遍以上。
//!
//! 只看访问密钥、口令哈希，以及至少 12 个字符的凭据：短的 `123456`、`qwerty`、`abcdef` 是真实世界的弱口令，
//! 是要报出来的发现（GRF-002），不在这里压。整串同一字符的由 [`super::placeholder`] 处理。

use clairmap_contracts::ontology::EntityType;

use super::{NoiseContext, NoiseFilter, NoiseVerdict};

pub(crate) static SEQUENTIAL_VALUE: SequentialValue = SequentialValue;

pub(crate) const NAME: &str = "sequential_value";

/// 凭据要看的最短长度（字符）。
const MIN_CREDENTIAL_LEN: usize = 12;

/// 顺序串（小写）。值是其中某一条的连续一段就算顺序串。
const SEQUENCES: [&str; 8] = [
    "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz0123456789+/",
    "0123456789abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz+/",
    "0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz",
    "0123456789012345678901234567890123456789012345678901234567890123456789",
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "zyxwvutsrqponmlkjihgfedcba9876543210zyxwvutsrqponmlkjihgfedcba",
    "9876543210987654321098765432109876543210987654321098765432109876543210",
    "1234567890qwertyuiopasdfghjklzxcvbnm1234567890qwertyuiopasdfghjklzxcvbnm",
];

/// 键盘列：`1qaz2wsx3edc…`。
const KEYBOARD_COLUMNS: &str =
    "1qaz2wsx3edc4rfv5tgb6yhn7ujm8ik,9ol.0p;/1qaz2wsx3edc4rfv5tgb6yhn7ujm";

pub(crate) struct SequentialValue;

impl NoiseFilter for SequentialValue {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        let value = ctx.value.trim();
        let applies = match ctx.entity_type {
            EntityType::AccessKey | EntityType::PasswordHash => value.len() >= 8,
            EntityType::Credential => value.chars().count() >= MIN_CREDENTIAL_LEN,
            _ => false,
        };
        if applies && value.is_ascii() && is_sequential(value) {
            NoiseVerdict::Example
        } else {
            NoiseVerdict::Keep
        }
    }
}

fn is_sequential(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    SEQUENCES.iter().any(|sequence| sequence.contains(&lower))
        || KEYBOARD_COLUMNS.contains(&lower)
        || short_period(lower.as_bytes())
}

/// 周期不超过 4、至少重复三遍、周期内不止一种字符（同一字符的整串归占位符）。
fn short_period(bytes: &[u8]) -> bool {
    (2..=4).any(|period| {
        bytes.len() >= period * 3
            && bytes[..period].iter().any(|byte| *byte != bytes[0])
            && bytes
                .iter()
                .enumerate()
                .all(|(index, byte)| *byte == bytes[index % period])
    })
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(entity_type: EntityType, value: &str) -> NoiseVerdict {
        SEQUENTIAL_VALUE.judge(&NoiseContext {
            entity_type,
            value,
            line: value,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn ext_008_sequential_value_marks_fake_keys() {
        // REQ: EXT-008
        for (entity_type, value) in [
            (EntityType::AccessKey, "ABCDEFGHIJKLMNOPQRST"),
            (EntityType::Credential, "0123456789abcdef0123456789abcdef"),
            (EntityType::Credential, "qwertyuiopasdfghjkl"),
            (EntityType::Credential, "1qaz2wsx3edc4rfv"),
            (EntityType::Credential, "abcdabcdabcdabcd"),
            (EntityType::PasswordHash, "12345678901234567890123456789012"),
            (EntityType::AccessKey, "zyxwvutsrqponmlk"),
        ] {
            assert_eq!(judge(entity_type, value), NoiseVerdict::Example, "{value}");
        }
    }

    #[test]
    fn ext_008_sequential_value_keeps_weak_passwords_and_real_keys() {
        // REQ: EXT-008
        for (entity_type, value) in [
            // 短的弱口令是真实发现
            (EntityType::Credential, "123456"),
            (EntityType::Credential, "qwerty"),
            (EntityType::Credential, "abcdef123"),
            (EntityType::AccessKey, "AKIAPYV5HL5PX8MAN3Y1"),
            (
                EntityType::Credential,
                "bMO7vGVIDQaG46HJ1Q6thFDcOerXBg3MRr8PCrTP",
            ),
            (
                EntityType::Credential,
                "0123456789abcdef0123456789abcdef0124567",
            ),
            (EntityType::Url, "abcdefghijklmnop"),
        ] {
            assert_eq!(judge(entity_type, value), NoiseVerdict::Keep, "{value}");
        }
    }
}
