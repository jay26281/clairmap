//! 样例执行与 `rule test --text`（ADR-0039 D96 第 7 点），经
//! [`Ruleset::run_samples`](crate::engine::Ruleset::run_samples) 与
//! [`Ruleset::test_text`](crate::engine::Ruleset::test_text) 暴露。
//!
//! 每条规则的正样例：构造块（普通规则一个 `paragraph` 块；键值规则把样例文本按第一个 `=` 或 `:` 拆成键与值，
//! 构造 `key_value` 块；样例有多行且每行都像 `键 = 值` 时每行一块；文本是认得出的二维码键值形态
//! （`WIFI:`、`MECARD:`、vCard、`otpauth://`，见 `engine::qr`）时整段是一个 `qr_code` 块），只跑这条规则（加上示例值与降噪），
//! 断言至少一个该规则的提及；给了 `expect` 时原文相等；`expect_type`、`expect_normalized`、`expect_attributes`（子集）、
//! `expect_example`、`expect_nested` 逐项核对。负样例：该规则不产出任何提及。
//! 失败只报规则 ID、样例下标与失败方式，不带样例文本（LOG-004）。
//!
//! YARA 规则在核心里不匹配，样例跳过（worker 侧的事，8b）。只打标签的规则的正样例以标签命中为准。

use clairmap_contracts::ir::{BlockKind, Locator, TextOrigin};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rule_cmd::{RuleHit, SampleFailure, SampleFailureKind, SampleReport};
use clairmap_contracts::rulepack::Example;

use crate::engine::matching::TagHit;
use crate::engine::rule::Matcher;
use crate::engine::{BlockInput, CandidateMention, Compiled, Extraction};

/// 样例与 `rule test` 的文档 ID。
const SAMPLE_DOCUMENT_ID: &str = "doc_sample";

/// `键 = 值` 的拆分：第一个 `=` 或 `:`（先出现的那个）。键为空时不算。
fn split_key_value(text: &str) -> Option<(&str, &str)> {
    let at = text
        .char_indices()
        .find(|(_, c)| *c == '=' || *c == ':')
        .map(|(at, _)| at)?;
    let key = text[..at].trim();
    let value = text[at + 1..].trim();
    (!key.is_empty()).then_some((key, value))
}

/// 样例文本里的块：`(键, 值)`，键为空时是普通块。
fn sample_blocks(text: &str, key_value: bool) -> Vec<(String, String)> {
    if !key_value {
        return vec![(String::new(), text.to_string())];
    }
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let non_empty: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| !line.is_empty())
        .collect();
    if non_empty.len() > 1 && non_empty.iter().all(|line| split_key_value(line).is_some()) {
        return lines
            .iter()
            .filter_map(|line| {
                split_key_value(line).map(|(key, value)| (key.to_string(), value.to_string()))
            })
            .collect();
    }
    match split_key_value(text) {
        Some((key, value)) => vec![(key.to_string(), value.to_string())],
        None => vec![(String::new(), text.to_string())],
    }
}

/// 对一段文本只跑 `target` 里的规则。
fn run_text(
    ruleset: &Compiled,
    target: &str,
    text: &str,
    key_value: bool,
) -> (Extraction, Vec<TagHit>) {
    let mut session = ruleset.begin_filtered(SAMPLE_DOCUMENT_ID, target);
    let locator = Locator::default();
    // 文本是认得出的二维码键值形态时整段是一个 `qr_code` 块，不按 `键 = 值` 拆。
    let qr_code = !crate::engine::qr::split(text).is_empty();
    let blocks = sample_blocks(text, key_value && !qr_code);
    for (seq, (key, value)) in blocks.iter().enumerate() {
        let kind = if qr_code {
            BlockKind::QrCode
        } else if key.is_empty() {
            BlockKind::Paragraph
        } else {
            BlockKind::KeyValue { key: key.clone() }
        };
        session
            .feed(&BlockInput {
                seq: seq as u32,
                block_id: "blk_sample",
                parent_seq: None,
                kind: &kind,
                text: value,
                locator: &locator,
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            })
            .expect("样例没有时限、不限候选数");
    }
    session.finish_with_tags().expect("样例没有时限")
}

fn is_key_value(ruleset: &Compiled, target: &str) -> bool {
    ruleset
        .rules_of_target(target)
        .into_iter()
        .any(|index| matches!(ruleset.rules[index].matcher, Matcher::KeyValue(_)))
}

fn mention_hits<'a>(reference: &str, extraction: &'a Extraction) -> Vec<&'a CandidateMention> {
    extraction
        .mentions
        .iter()
        .filter(|mention| mention.rule == reference)
        .collect()
}

/// 正样例的核对；通过返回 `None`。
fn check_positive(
    produces: Option<EntityType>,
    mentions: &[&CandidateMention],
    tag_hits: &[TagHit],
    example: &Example,
) -> Option<SampleFailureKind> {
    if produces.is_none() {
        // 只打标签的规则：有一次原文相等的标签命中就通过。
        let hit = tag_hits.iter().any(|hit| {
            example
                .expect
                .as_ref()
                .is_none_or(|expected| &hit.raw == expected)
        });
        return (!hit).then_some(SampleFailureKind::Missed);
    }
    // `?` 会把“没找到”变成 None（= 通过），这里找不到就是漏检。
    let mut mains = mentions.iter().filter(|mention| mention.parent.is_none());
    let main = match &example.expect {
        Some(expected) => mains.find(|mention| &mention.raw == expected),
        None => mains.next(),
    };
    let Some(main) = main else {
        return Some(SampleFailureKind::Missed);
    };
    if example
        .expect_type
        .is_some_and(|expected| expected != main.entity_type)
    {
        return Some(SampleFailureKind::WrongType);
    }
    if example
        .expect_normalized
        .as_ref()
        .is_some_and(|expected| main.normalized.as_deref() != Some(expected.as_str()))
    {
        return Some(SampleFailureKind::WrongNormalized);
    }
    if example
        .expect_attributes
        .iter()
        .any(|attribute| !main.attributes.contains(attribute))
    {
        return Some(SampleFailureKind::WrongAttributes);
    }
    if let Some(expected) = &example.expect_describes {
        let Some(description) = &main.description else {
            return Some(SampleFailureKind::WrongAttributes);
        };
        if expected.target.as_deref().is_some_and(|value| {
            description.target.as_ref().map(|slot| slot.text.as_str()) != Some(value)
        }) || expected.class.as_deref().is_some_and(|value| {
            description.class.as_ref().map(|(class, _)| class.as_str()) != Some(value)
        }) || expected.purpose.as_deref().is_some_and(|value| {
            description.purpose.as_ref().map(|slot| slot.text.as_str()) != Some(value)
        }) {
            return Some(SampleFailureKind::WrongAttributes);
        }
    }
    if example
        .expect_example
        .is_some_and(|expected| expected != main.example)
    {
        return Some(SampleFailureKind::WrongExample);
    }
    for nested in &example.expect_nested {
        let found = mentions.iter().any(|mention| {
            mention.parent.as_deref() == Some(main.id.as_str())
                && mention.entity_type == nested.entity_type
                && mention.raw == nested.value
        });
        if !found {
            return Some(SampleFailureKind::WrongNested);
        }
    }
    None
}

pub(crate) fn run(ruleset: &Compiled, target: &str) -> SampleReport {
    let mut report = SampleReport::default();
    for index in ruleset.rules_of_target(target) {
        let rule = &ruleset.rules[index];
        if matches!(rule.matcher, Matcher::Yara(_)) {
            continue;
        }
        let reference = rule.reference.clone();
        let key_value = matches!(rule.matcher, Matcher::KeyValue(_));
        for (position, example) in rule.examples.positive.iter().enumerate() {
            let (extraction, tag_hits) = run_text(ruleset, &reference, &example.text, key_value);
            let mentions = mention_hits(&reference, &extraction);
            let kind = if produces_tag_only(rule) {
                check_positive(None, &mentions, &tag_hits, example)
            } else {
                if mentions.is_empty() {
                    Some(SampleFailureKind::Missed)
                } else {
                    check_positive(rule.produces, &mentions, &tag_hits, example)
                }
            };
            match kind {
                Some(kind) => report.failed.push(SampleFailure {
                    rule: reference.clone(),
                    index: position as u32,
                    positive: true,
                    kind,
                }),
                None => report.passed += 1,
            }
        }
        for (position, example) in rule.examples.negative.iter().enumerate() {
            let (extraction, tag_hits) = run_text(ruleset, &reference, &example.text, key_value);
            let hit = if produces_tag_only(rule) {
                tag_hits.iter().any(|hit| hit.rule == index)
            } else {
                mention_hits(&reference, &extraction)
                    .iter()
                    .any(|mention| mention.parent.is_none())
            };
            if hit {
                report.failed.push(SampleFailure {
                    rule: reference.clone(),
                    index: position as u32,
                    positive: false,
                    kind: SampleFailureKind::Unexpected,
                });
            } else {
                report.passed += 1;
            }
        }
    }
    report
}

fn produces_tag_only(rule: &crate::engine::rule::CompiledRule) -> bool {
    rule.tag_only()
}

/// `rule test --text`：一个块（文本像 `键 = 值` 而目标里有键值规则时是 `key_value` 块；像二维码的键值内容时是
/// `qr_code` 块），返回命中。
pub(crate) fn test_text(ruleset: &Compiled, target: &str, text: &str) -> Vec<RuleHit> {
    if ruleset.rules_of_target(target).is_empty() {
        return Vec::new();
    }
    let key_value = is_key_value(ruleset, target) && split_key_value(text).is_some();
    let (extraction, tag_hits) = run_text(ruleset, target, text, key_value);
    let mut hits: Vec<RuleHit> = extraction
        .mentions
        .iter()
        .map(|mention| {
            let tags = ruleset
                .rule_by_reference(&mention.rule)
                .map(|index| ruleset.rules[index].tags.clone())
                .unwrap_or_default();
            RuleHit {
                rule: mention.rule.clone(),
                entity_type: Some(mention.entity_type),
                raw: mention.raw.clone(),
                normalized: mention.normalized.clone(),
                block_id: Some(mention.block_id.clone()),
                span: mention.span,
                confidence: mention.confidence,
                attributes: mention.attributes.clone(),
                tags,
            }
        })
        .collect();
    for hit in tag_hits {
        let Some(rule) = ruleset.rules.get(hit.rule) else {
            continue;
        };
        hits.push(RuleHit {
            rule: rule.reference.clone(),
            entity_type: None,
            raw: hit.raw.clone(),
            normalized: None,
            block_id: Some("blk_sample".to_string()),
            span: hit.span,
            confidence: rule.base_confidence(),
            attributes: Vec::new(),
            tags: rule.tags.clone(),
        });
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use clairmap_contracts::common::Span;

    /// 测试用的提及；除原文与父 ID 外都是占位值。
    fn mention(raw: &str, parent: Option<&str>) -> CandidateMention {
        CandidateMention {
            description: None,
            id: "men_sample".to_string(),
            block_id: "blk_sample".to_string(),
            span: Span {
                start: 0,
                end: raw.len() as u32,
            },
            parts: Vec::new(),
            entity_type: EntityType::Credential,
            raw: raw.to_string(),
            normalized: None,
            canon_v: None,
            rule: "pack.test/rule".to_string(),
            pack_version: "1.0.0".to_string(),
            confidence: 0.9,
            attributes: Vec::new(),
            example: false,
            partial: false,
            unbound: false,
            parent: parent.map(|value| value.to_string()),
        }
    }

    /// 测试用的样例；只带 `expect`。
    fn example(expect: Option<&str>) -> Example {
        Example {
            text: String::new(),
            expect: expect.map(|value| value.to_string()),
            expect_type: None,
            expect_normalized: None,
            expect_attributes: Vec::new(),
            expect_example: None,
            expect_nested: Vec::new(),
            expect_describes: None,
        }
    }

    #[test]
    fn ext_005_check_positive_reports_missed_when_expect_not_found() {
        let owned = mention("tk_demo_9f2c", None);
        let mentions = vec![&owned];
        assert_eq!(
            check_positive(
                Some(EntityType::Credential),
                &mentions,
                &[],
                &example(Some("tk_other")),
            ),
            Some(SampleFailureKind::Missed),
            "期望值不在提及里是漏检，不是通过"
        );
    }

    #[test]
    fn ext_005_check_positive_reports_missed_without_main_mention() {
        // 只有嵌套提及（有父 ID）不算主提及。
        let owned = mention("tk_demo_9f2c", Some("men_parent"));
        let nested_only = vec![&owned];
        assert_eq!(
            check_positive(
                Some(EntityType::Credential),
                &nested_only,
                &[],
                &example(None),
            ),
            Some(SampleFailureKind::Missed)
        );
        assert_eq!(
            check_positive(Some(EntityType::Credential), &[], &[], &example(None),),
            Some(SampleFailureKind::Missed),
            "一个主提及都没有也是漏检"
        );
    }

    #[test]
    fn ext_005_check_positive_passes_on_matching_main_mention() {
        let owned = mention("tk_demo_9f2c", None);
        let mentions = vec![&owned];
        assert_eq!(
            check_positive(
                Some(EntityType::Credential),
                &mentions,
                &[],
                &example(Some("tk_demo_9f2c")),
            ),
            None
        );
    }

    #[test]
    fn ext_005_sample_blocks_split_key_value_at_first_delimiter() {
        assert_eq!(
            sample_blocks("password = Admin@123", true),
            vec![("password".to_string(), "Admin@123".to_string())]
        );
        assert_eq!(
            sample_blocks("url: jdbc:mysql://192.0.2.5/db", true),
            vec![("url".to_string(), "jdbc:mysql://192.0.2.5/db".to_string())]
        );
        assert_eq!(
            sample_blocks(
                "spring.datasource.url = jdbc:mysql://192.0.2.5/db\nspring.datasource.username = root",
                true
            ),
            vec![
                (
                    "spring.datasource.url".to_string(),
                    "jdbc:mysql://192.0.2.5/db".to_string()
                ),
                ("spring.datasource.username".to_string(), "root".to_string()),
            ]
        );
        assert_eq!(
            sample_blocks("just a value", true),
            vec![(String::new(), "just a value".to_string())],
            "拆不出键的样例是普通块"
        );
        assert_eq!(
            sample_blocks("password = x", false),
            vec![(String::new(), "password = x".to_string())],
            "非键值规则的样例是一个段落块"
        );
        assert_eq!(split_key_value("= x"), None);
    }
}
