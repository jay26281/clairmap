//! 集成测试共用的小规则包、词典与喂块工具。规则包都用用户包的限额（内置包只在写法检查的测试里单独出现）。

#![allow(dead_code)]

use std::collections::BTreeSet;
use std::time::Instant;

use clairmap_contracts::common::Span;
use clairmap_contracts::dictionary::{Dictionary, Vocabulary};
use clairmap_contracts::ir::{BlockKind, HiddenReason, Locator, TextOrigin};
use clairmap_contracts::ontology::{AttributePair, EntityType};
use clairmap_contracts::rule_cmd::PackIssueCode;
use clairmap_contracts::rulepack::RulePack;
use clairmap_rules::engine::{BlockInput, Budget, DocInput, Extraction, Ruleset, RulesetInput};
use clairmap_rules::pack::{LoadLimits, LoadReport, PackOrigin, parse_pack};

pub fn vocabulary() -> Vocabulary {
    toml::from_str(include_str!("../../data/vocab.toml")).expect("词表可以解析")
}

/// 一个测试规则包：ID 是 `example.test`。
pub fn test_pack(rules: &str) -> RulePack {
    test_pack_as("example.test", rules)
}

/// 指定 ID 的测试规则包。
pub fn test_pack_as(id: &str, rules: &str) -> RulePack {
    let text = format!(
        "format_version = 1\nid = \"{id}\"\nname = \"test\"\nversion = \"1.0.0\"\n{}{rules}",
        if rules.trim().is_empty() {
            "rules = []\n"
        } else {
            ""
        }
    );
    parse_pack(&text, &LoadLimits::USER).expect("规则包可以解析")
}

/// 指定 ID 与版本的测试规则包。
pub fn test_pack_versioned(id: &str, version: &str, rules: &str) -> RulePack {
    let text = format!(
        "format_version = 1\nid = \"{id}\"\nname = \"test\"\nversion = \"{version}\"\n{rules}"
    );
    parse_pack(&text, &LoadLimits::USER).expect("规则包可以解析")
}

pub fn dictionary(text: &str) -> Dictionary {
    toml::from_str(text).expect("词典可以解析")
}

pub fn compile(packs: &[RulePack]) -> (Ruleset, LoadReport) {
    compile_with(
        &packs
            .iter()
            .cloned()
            .map(|pack| (pack, PackOrigin::Imported { signed: true }))
            .collect::<Vec<_>>(),
        &BTreeSet::new(),
        Vec::new(),
    )
}

pub fn compile_with(
    packs: &[(RulePack, PackOrigin)],
    disabled: &BTreeSet<String>,
    dictionaries: Vec<Dictionary>,
) -> (Ruleset, LoadReport) {
    clairmap_rules::engine::compile(RulesetInput {
        packs: packs.to_vec(),
        disabled,
        dictionaries,
        registry: None,
        vocabulary: &vocabulary(),
        limits_user: LoadLimits::USER,
    })
}

pub fn disabled(entries: &[&str]) -> BTreeSet<String> {
    entries.iter().map(|entry| entry.to_string()).collect()
}

/// 喂给会话的一块（测试用）。
#[derive(Clone)]
pub struct InputBlock<'a> {
    pub id: &'a str,
    pub kind: BlockKind,
    pub text: &'a str,
    pub parent: Option<u32>,
    pub source_span: Option<Span>,
    pub hidden: Option<HiddenReason>,
    pub origin: TextOrigin,
    pub confidence: Option<f32>,
    /// 定位（只有 `source_span` 参与拼接）。
    pub locator: Locator,
}

impl<'a> InputBlock<'a> {
    pub fn paragraph(id: &'a str, text: &'a str) -> Self {
        Self {
            id,
            kind: BlockKind::Paragraph,
            text,
            parent: None,
            source_span: None,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
            locator: Locator::default(),
        }
    }

    pub fn key_value(id: &'a str, key: &str, text: &'a str) -> Self {
        Self {
            kind: BlockKind::KeyValue {
                key: key.to_string(),
            },
            ..Self::paragraph(id, text)
        }
    }

    pub fn metadata(id: &'a str, name: &str, text: &'a str, parent: u32) -> Self {
        Self {
            kind: BlockKind::Metadata {
                name: name.to_string(),
            },
            parent: Some(parent),
            ..Self::paragraph(id, text)
        }
    }

    pub fn cell(id: &'a str, row: u32, column: u32, text: &'a str, parent: u32) -> Self {
        Self {
            kind: BlockKind::TableCell {
                row,
                column,
                row_span: 1,
                col_span: 1,
            },
            parent: Some(parent),
            ..Self::paragraph(id, text)
        }
    }

    pub fn parent(mut self, seq: u32) -> Self {
        self.parent = Some(seq);
        self
    }

    pub fn kind(mut self, kind: BlockKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn source_span(mut self, start: u32, end: u32) -> Self {
        self.source_span = Some(Span { start, end });
        self.locator.source_span = self.source_span;
        self
    }

    pub fn origin(mut self, origin: TextOrigin) -> Self {
        self.origin = origin;
        self
    }

    pub fn confidence(mut self, confidence: f32) -> Self {
        self.confidence = Some(confidence);
        self
    }

    pub fn block_input(&self, seq: u32) -> BlockInput<'_> {
        BlockInput {
            seq,
            block_id: self.id,
            parent_seq: self.parent,
            kind: &self.kind,
            text: self.text,
            locator: &self.locator,
            hidden: self.hidden,
            origin: self.origin,
            confidence: self.confidence,
        }
    }
}

pub fn run(ruleset: &Ruleset, blocks: &[InputBlock<'_>]) -> Extraction {
    run_budget(
        ruleset,
        blocks,
        Budget {
            deadline: None,
            max_mentions: 10_000,
        },
    )
}

pub fn run_budget(ruleset: &Ruleset, blocks: &[InputBlock<'_>], budget: Budget) -> Extraction {
    let mut session = ruleset.begin(
        DocInput {
            document_id: "doc_test".into(),
        },
        budget,
    );
    for (seq, block) in blocks.iter().enumerate() {
        session.feed(&block.block_input(seq as u32)).expect("喂块");
    }
    session.finish().expect("结束")
}

/// 把若干段文本各喂成一个段落块（块 ID `blk_0`、`blk_1`…）。
pub fn lines(ruleset: &Ruleset, texts: &[&str]) -> Extraction {
    let blocks: Vec<InputBlock<'_>> = texts
        .iter()
        .enumerate()
        .map(|(seq, text)| InputBlock::paragraph(leak(&format!("blk_{seq}")), text))
        .collect();
    run(ruleset, &blocks)
}

/// 测试里把块 ID 变成 `'static`（泄漏几十个字节无妨）。
pub fn leak(text: &str) -> &'static str {
    Box::leak(text.to_string().into_boxed_str())
}

/// 属性值。
pub fn attr<'a>(attributes: &'a [AttributePair], name: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.as_str())
}

/// 除缺样例之外的告警（测试里的规则大多不带样例）。
pub fn warnings_except_samples(report: &LoadReport) -> Vec<PackIssueCode> {
    report
        .warnings
        .iter()
        .filter(|warning| warning.code != PackIssueCode::MissingSamples)
        .map(|warning| warning.code)
        .collect()
}

pub fn near(left: f32, right: f32) -> bool {
    (left - right).abs() < 1e-4
}

pub fn codes(report: &LoadReport) -> Vec<PackIssueCode> {
    let mut codes: Vec<PackIssueCode> = report
        .errors
        .iter()
        .chain(report.warnings.iter())
        .map(|issue| issue.code)
        .collect();
    codes.sort_by_key(|code| format!("{code:?}"));
    codes
}

pub fn issue(
    report: &LoadReport,
    code: PackIssueCode,
) -> Option<&clairmap_contracts::rule_cmd::PackIssue> {
    report
        .errors
        .iter()
        .chain(report.warnings.iter())
        .find(|issue| issue.code == code)
}

pub fn entity_type(mention: &clairmap_rules::engine::CandidateMention) -> EntityType {
    mention.entity_type
}

pub fn now() -> Instant {
    Instant::now()
}
