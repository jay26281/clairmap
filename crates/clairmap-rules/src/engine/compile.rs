//! 规则集的编译（ADR-0039 D96；裁决 V2–V5）：规则包、词典、词表 → 编译好的规则、门控自动机、示例值、指纹。
//!
//! 一个包里某条规则有问题时只跳过那一条，问题全部记进 [`LoadReport`]；包级的问题（冒用 `clairmap.` 前缀）
//! 跳过整个包。停用的规则照常编译（`rule test` 与样例要用），只是不参与抽取。
//!
//! 加载时检查（规则级，有问题的那条规则不加载）：
//!
//! - 正则的写法（[`StyleProblem`]）：Unicode 词边界一律是错误；Unicode 的 `\d \w \s` 与不带上界的 `.* .+`
//!   内置包是错误、用户包是告警（裁决 V2）；
//! - 限额：正则长度、关键词数与长度、YARA 源码大小（裁决 V3）；
//! - 命名捕获组存在（`value_group`、`attributes.group`、`nested.group`）；
//! - 校验器与 `produces` 相容、嵌套类型与主提及相容；
//! - 字段之间的配合与取值范围（契约文档里写明、Schema 表达不了的）。
//!
//! 只告警的：缺正样例或负样例、词表之外的属性名 / 取值 / 标签、用户包的正则写法。

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use clairmap_contracts::dictionary::{Dictionary, DictionaryKind};
use clairmap_contracts::ontology::{AttributePair, EntityType};
use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode};
use clairmap_contracts::rulepack::{
    ContextBoost, Examples, Matcher, NestedRelation, Rule, RuleAttribute,
};
use clairmap_contracts::worker::YARA_SOURCES_MAX;

use super::examples::ExampleRanges;
use super::fingerprint::{
    FingerprintInput, dictionary_part, fingerprint, registry_part, vocabulary_part,
};
use super::gate::{GateBuilder, GateHits};
use super::rule::{
    AttributeSource, CompiledAttribute, CompiledContext, CompiledKeyValue, CompiledKeywords,
    CompiledNested, CompiledRegex, DEFAULT_CONFIDENCE, DEFAULT_MAX_LEN, KEYWORD_SHARD_PATTERNS,
    capture_index,
};
use super::util::key_last_segment;
use super::{Compiled, PackInfo, RulesetInput, YaraRuleRef};
use crate::engine::normalize::normalize_term;
use crate::engine::rule::{CompiledRule, Matcher as CompiledMatcher, RuleGate};
use crate::pack::{
    LoadLimits, LoadReport, MAX_GATE_LITERALS, MIN_LITERAL_BYTES, PackOrigin, StyleProblem,
    check_style, nested_compatible, required_literals, static_rule_issues, struct_digest,
    validator_compatible,
};
use crate::vocab::Vocab;

/// 一条规则的加载问题收集器：带规则 ID 与字段路径。`failed` 说明这条规则不能加载。
struct RuleIssues<'a> {
    rule_id: &'a str,
    errors: &'a mut Vec<PackIssue>,
    warnings: &'a mut Vec<PackIssue>,
    failed: bool,
}

impl RuleIssues<'_> {
    fn error(&mut self, code: PackIssueCode, field: String) {
        self.failed = true;
        self.errors.push(PackIssue {
            code,
            rule: Some(self.rule_id.to_string()),
            field: Some(field),
            line: None,
        });
    }

    fn warn(&mut self, code: PackIssueCode, field: Option<String>) {
        self.warnings.push(PackIssue {
            code,
            rule: Some(self.rule_id.to_string()),
            field,
            line: None,
        });
    }
}

/// 编译一个包时各条规则共用的上下文。
struct PackContext<'a> {
    pack_version: &'a str,
    builtin: bool,
    limits: &'a LoadLimits,
    dictionaries: &'a BTreeMap<String, Dictionary>,
    vocab: &'a Vocab,
    gate: &'a mut GateBuilder,
    /// 这条规则现在是否参与抽取（决定它占不占 YARA 的条数与字节额度）。
    running: bool,
    yara_count: &'a mut usize,
    yara_bytes: &'a mut usize,
}

/// 同一 ID 的词典只留版本最高的那一份，按 ID 排序。
pub(crate) fn select_dictionaries(dictionaries: &[Dictionary]) -> BTreeMap<String, Dictionary> {
    let mut selected: BTreeMap<String, Dictionary> = BTreeMap::new();
    for dictionary in dictionaries {
        match selected.get(&dictionary.id) {
            Some(current)
                if version_cmp(&current.version, &dictionary.version) != Ordering::Less => {}
            _ => {
                selected.insert(dictionary.id.clone(), dictionary.clone());
            }
        }
    }
    selected
}

/// 语义化版本的大致比较：按 `.`、`-`、`+` 分段，数字段按数值比较，其余按文本比较。
fn version_cmp(left: &str, right: &str) -> Ordering {
    fn parts(text: &str) -> impl Iterator<Item = (u8, u64, &str)> {
        text.split(['.', '-', '+'])
            .map(|piece| match piece.parse::<u64>() {
                Ok(number) => (0, number, ""),
                Err(_) => (1, 0, piece),
            })
    }
    parts(left).cmp(parts(right))
}

/// 编译一个规则的正则：长度限额、写法检查、按限额编译。`style` 为假时不做写法检查
/// （排除模式与示例值的正则只对抽出来的值跑，不扫块）。
fn compile_regex(
    pattern: &str,
    field: &str,
    style: bool,
    ctx: &PackContext<'_>,
    issues: &mut RuleIssues<'_>,
) -> Option<regex::Regex> {
    if pattern.len() > ctx.limits.max_pattern_bytes {
        issues.error(PackIssueCode::PatternTooLong, field.to_string());
        return None;
    }
    if style && let Some(report) = check_style(pattern) {
        if report.has(StyleProblem::UnicodeBoundary) {
            issues.error(PackIssueCode::RegexUnicodeBoundary, field.to_string());
            return None;
        }
        let mut rejected = false;
        for (problem, code) in [
            (StyleProblem::UnicodeClass, PackIssueCode::RegexUnicodeClass),
            (
                StyleProblem::UnboundedRepeat,
                PackIssueCode::RegexUnboundedRepeat,
            ),
        ] {
            if report.has(problem) {
                if ctx.builtin {
                    issues.error(code, field.to_string());
                    rejected = true;
                } else {
                    issues.warn(code, Some(field.to_string()));
                }
            }
        }
        if rejected {
            return None;
        }
    }
    match regex::RegexBuilder::new(pattern)
        .size_limit(ctx.limits.regex_size_limit)
        .dfa_size_limit(ctx.limits.dfa_size_limit)
        .nest_limit(ctx.limits.nest_limit)
        .build()
    {
        Ok(regex) => Some(regex),
        Err(regex::Error::CompiledTooBig(_)) => {
            issues.error(PackIssueCode::RegexTooBig, field.to_string());
            None
        }
        Err(_) => {
            issues.error(PackIssueCode::RegexInvalid, field.to_string());
            None
        }
    }
}

/// 命名捕获组在哪条正则里：主正则（正则规则的匹配器，键值规则的值正则），键值规则另有键路径的正则。
#[derive(Clone, Copy)]
struct Captures<'a> {
    main: Option<&'a CompiledRegex>,
    key: Option<&'a regex::Regex>,
}

impl Captures<'_> {
    fn resolve(&self, name: &str) -> Option<AttributeSource> {
        if let Some(main) = self.main
            && let Some(index) = capture_index(&main.regex, name)
        {
            return Some(AttributeSource::Group {
                value: Some(index),
                key: None,
            });
        }
        if let Some(key) = self.key
            && let Some(index) = capture_index(key, name)
        {
            return Some(AttributeSource::Group {
                value: None,
                key: Some(index),
            });
        }
        None
    }
}

fn compile_attribute(
    attribute: &RuleAttribute,
    captures: Captures<'_>,
    field: &str,
    issues: &mut RuleIssues<'_>,
) -> Option<CompiledAttribute> {
    let source = match (&attribute.value, &attribute.group) {
        (Some(value), None) => AttributeSource::Static(value.clone()),
        (None, Some(group)) => match captures.resolve(group) {
            Some(source) => source,
            None => {
                issues.error(PackIssueCode::ValueGroupMissing, field.to_string());
                return None;
            }
        },
        // 两个都填或都没填由 static_rule_issues 报错。
        _ => AttributeSource::Static(String::new()),
    };
    Some(CompiledAttribute {
        name: attribute.name.clone(),
        source,
    })
}

/// 关键词匹配器：自己的词条加引用的词典词条，归一、去重、建自动机，并把可用的词条登记进门控。
/// 返回门控的结论：`None` 表示这条规则每个块都要跑。
#[allow(clippy::too_many_arguments)]
fn compile_keywords(
    terms: &[String],
    dictionary: Option<&Dictionary>,
    case_insensitive: bool,
    whole_word: bool,
    produces: Option<EntityType>,
    field: &str,
    ctx: &mut PackContext<'_>,
    rule_index: usize,
    issues: &mut RuleIssues<'_>,
) -> Option<(CompiledKeywords, RuleGate)> {
    let mut raw: Vec<(String, Vec<AttributePair>)> = terms
        .iter()
        .map(|term| (term.clone(), Vec::new()))
        .collect();
    if let Some(dictionary) = dictionary {
        for (position, entry) in dictionary.entries.iter().enumerate() {
            check_entry_attributes(
                &entry.attributes,
                produces,
                ctx.vocab,
                &format!("entries[{position}].attributes"),
                issues,
            );
            raw.push((entry.key.clone(), entry.attributes.clone()));
        }
    }
    if raw.len() > ctx.limits.max_terms {
        issues.error(PackIssueCode::TooManyTerms, format!("{field}.terms"));
        return None;
    }
    if raw
        .iter()
        .any(|(term, _)| term.len() > ctx.limits.max_term_bytes)
    {
        issues.error(PackIssueCode::TermTooLong, format!("{field}.terms"));
        return None;
    }
    // 归一后相同的词条只留一个模式，属性合并。
    let mut patterns: Vec<String> = Vec::new();
    let mut entry_attributes: Vec<Vec<AttributePair>> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (term, attributes) in raw {
        let normalized = normalize_term(&term);
        if normalized.is_empty() {
            continue;
        }
        match seen.get(normalized.as_ref()) {
            Some(&index) => extend_attributes(&mut entry_attributes[index], attributes),
            None => {
                seen.insert(normalized.to_string(), patterns.len());
                patterns.push(normalized.into_owned());
                entry_attributes.push(attributes);
            }
        }
    }
    // 最左最长的语义：模式按长度降序排好后用 LeftmostFirst（同一位置上列表里靠前的、也就是最长的胜出）；
    // 再按 KEYWORD_SHARD_PATTERNS 分片建自动机（原因见 CompiledKeywords），词条的属性跟着模式一起排。
    let mut order: Vec<usize> = (0..patterns.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(patterns[index].len()));
    let patterns: Vec<String> = order.iter().map(|&index| patterns[index].clone()).collect();
    entry_attributes = order
        .iter()
        .map(|&index| entry_attributes[index].clone())
        .collect();
    let mut shards = Vec::new();
    for chunk in patterns.chunks(KEYWORD_SHARD_PATTERNS) {
        match aho_corasick::AhoCorasick::builder()
            .match_kind(aho_corasick::MatchKind::LeftmostFirst)
            .ascii_case_insensitive(case_insensitive)
            .build(chunk)
        {
            Ok(ac) => shards.push(ac),
            Err(_) => {
                issues.error(PackIssueCode::Schema, field.to_string());
                return None;
            }
        }
    }
    // 词条都能进门控（至少 3 字节、数量有限）时，块里没有任何词条就不跑这条规则。
    let gate = if !patterns.is_empty()
        && patterns.len() <= MAX_GATE_LITERALS
        && patterns
            .iter()
            .all(|pattern| pattern.len() >= MIN_LITERAL_BYTES)
    {
        let literals: Vec<Vec<u8>> = patterns
            .iter()
            .map(|pattern| pattern.as_bytes().to_ascii_lowercase())
            .collect();
        if ctx.gate.add(rule_index, &literals, false) {
            RuleGate::Literals
        } else {
            RuleGate::None
        }
    } else {
        RuleGate::None
    };
    Some((
        CompiledKeywords {
            shards,
            whole_word,
            entry_attributes,
        },
        gate,
    ))
}

/// 词典词条附带的属性在词表里吗（只告警）。
fn check_entry_attributes(
    attributes: &[AttributePair],
    produces: Option<EntityType>,
    vocab: &Vocab,
    field: &str,
    issues: &mut RuleIssues<'_>,
) {
    for (position, attribute) in attributes.iter().enumerate() {
        match vocab.check_attribute(produces, &attribute.name, &attribute.value) {
            Some(code @ (PackIssueCode::UnknownAttribute | PackIssueCode::UnknownTag)) => {
                issues.warn(code, Some(format!("{field}[{position}].name")));
            }
            Some(code) => issues.warn(code, Some(format!("{field}[{position}].value"))),
            None => {}
        }
    }
}

/// 同名的属性不重复加。
fn extend_attributes(target: &mut Vec<AttributePair>, additions: Vec<AttributePair>) {
    for addition in additions {
        if !target.iter().any(|existing| existing.name == addition.name) {
            target.push(addition);
        }
    }
}

/// 编译上下文；返回的布尔值是必需词有没有登记进门控（没登记的规则不能进门控，否则永远跑不到）。
fn compile_context(
    context: &ContextBoost,
    ctx: &mut PackContext<'_>,
    rule_index: usize,
) -> (CompiledContext, bool) {
    let mut patterns: Vec<String> = context
        .required
        .iter()
        .map(|word| word.trim().to_lowercase())
        .filter(|word| !word.is_empty())
        .collect();
    let required = patterns.len();
    patterns.extend(
        context
            .keywords
            .iter()
            .map(|word| word.trim().to_lowercase())
            .filter(|word| !word.is_empty()),
    );
    let ac = aho_corasick::AhoCorasick::builder()
        .match_kind(aho_corasick::MatchKind::LeftmostFirst)
        .ascii_case_insensitive(true)
        .build(&patterns)
        .unwrap_or_else(|error| panic!("上下文词建自动机失败：{error}"));
    let mut registered = true;
    if required > 0 {
        let words: Vec<Vec<u8>> = patterns[..required]
            .iter()
            .map(|word| word.as_bytes().to_vec())
            .collect();
        registered = ctx.gate.add(rule_index, &words, true);
    }
    (
        CompiledContext {
            ac,
            required,
            window: context.window as usize,
            weight: context.weight as f32,
        },
        registered,
    )
}

/// 编译一条规则。有任何错误时返回 `None`（问题已记进 `issues`）。
fn compile_rule(
    rule: &Rule,
    index: usize,
    reference: &str,
    ctx: &mut PackContext<'_>,
    rule_index: usize,
    issues: &mut RuleIssues<'_>,
) -> Option<CompiledRule> {
    for issue in static_rule_issues(rule, index) {
        issues.failed = true;
        issues.errors.push(issue);
    }
    let prefix = format!("rules[{index}]");
    let mut gate = RuleGate::None;
    let matcher: CompiledMatcher = match &rule.matcher {
        Matcher::Regex {
            pattern,
            value_group,
        } => {
            let regex = compile_regex(
                pattern,
                &format!("{prefix}.matcher.pattern"),
                true,
                ctx,
                issues,
            )?;
            let value_group = match value_group {
                Some(name) => match capture_index(&regex, name) {
                    Some(index) => Some(index),
                    None => {
                        issues.error(
                            PackIssueCode::ValueGroupMissing,
                            format!("{prefix}.matcher.value_group"),
                        );
                        return None;
                    }
                },
                None => None,
            };
            match required_literals(pattern) {
                Some(literals) if ctx.gate.add(rule_index, &literals, false) => {
                    gate = RuleGate::Literals
                }
                _ => gate = RuleGate::None,
            }
            CompiledMatcher::Regex(CompiledRegex {
                regex,
                value_group,
                pattern: pattern.as_str().into(),
            })
        }
        Matcher::Keywords {
            terms,
            dictionary,
            case_insensitive,
            whole_word,
        } => {
            let dictionary = match dictionary {
                Some(id) => match ctx
                    .dictionaries
                    .get(id)
                    .filter(|d| d.kind == DictionaryKind::Keywords)
                {
                    Some(dictionary) => Some(dictionary),
                    None => {
                        issues.error(
                            PackIssueCode::UnknownDictionary,
                            format!("{prefix}.matcher.dictionary"),
                        );
                        return None;
                    }
                },
                None => None,
            };
            let (keywords, keyword_gate) = compile_keywords(
                terms,
                dictionary,
                *case_insensitive,
                *whole_word,
                rule.produces,
                &format!("{prefix}.matcher"),
                ctx,
                rule_index,
                issues,
            )?;
            gate = keyword_gate;
            CompiledMatcher::Keywords(keywords)
        }
        Matcher::KeyValue {
            keys,
            key_pattern,
            value_pattern,
            value_group,
        } => {
            let mut key_regex: Option<regex::Regex> = None;
            let mut value: Option<CompiledRegex> = None;
            if let Some(pattern) = key_pattern {
                let regex = compile_regex(
                    pattern,
                    &format!("{prefix}.matcher.key_pattern"),
                    true,
                    ctx,
                    issues,
                )?;
                key_regex = Some(regex);
            }
            if let Some(pattern) = value_pattern {
                let regex = compile_regex(
                    pattern,
                    &format!("{prefix}.matcher.value_pattern"),
                    true,
                    ctx,
                    issues,
                )?;
                let value_group = match value_group {
                    Some(name) => match capture_index(&regex, name) {
                        Some(index) => Some(index),
                        None => {
                            issues.error(
                                PackIssueCode::ValueGroupMissing,
                                format!("{prefix}.matcher.value_group"),
                            );
                            return None;
                        }
                    },
                    None => None,
                };
                value = Some(CompiledRegex {
                    regex,
                    value_group,
                    pattern: pattern.as_str().into(),
                });
            }
            CompiledMatcher::KeyValue(CompiledKeyValue {
                keys: keys
                    .iter()
                    .map(|key| key_last_segment(key).to_lowercase())
                    .collect(),
                key_pattern: key_regex,
                value_pattern: value,
            })
        }
        Matcher::Yara { source } => {
            if source.len() > ctx.limits.max_yara_source_bytes {
                issues.error(
                    PackIssueCode::YaraTooLarge,
                    format!("{prefix}.matcher.source"),
                );
                return None;
            }
            *ctx.yara_bytes += source.len();
            if *ctx.yara_bytes > ctx.limits.max_yara_total_bytes {
                issues.error(
                    PackIssueCode::YaraTooLarge,
                    format!("{prefix}.matcher.source"),
                );
                return None;
            }
            if ctx.running {
                *ctx.yara_count += 1;
                if *ctx.yara_count > YARA_SOURCES_MAX {
                    issues.error(
                        PackIssueCode::YaraTooLarge,
                        format!("{prefix}.matcher.source"),
                    );
                    return None;
                }
            }
            CompiledMatcher::Yara(source.clone().into_boxed_str())
        }
    };

    let mut exclude = Vec::with_capacity(rule.exclude.len());
    for (position, pattern) in rule.exclude.iter().enumerate() {
        let regex = compile_regex(
            pattern,
            &format!("{prefix}.exclude[{position}]"),
            false,
            ctx,
            issues,
        )?;
        exclude.push(regex);
    }

    let captures = match &matcher {
        CompiledMatcher::Regex(regex) => Captures {
            main: Some(regex),
            key: None,
        },
        CompiledMatcher::KeyValue(key_value) => Captures {
            main: key_value.value_pattern.as_ref(),
            key: key_value.key_pattern.as_ref(),
        },
        _ => Captures {
            main: None,
            key: None,
        },
    };
    let mut attributes = Vec::with_capacity(rule.attributes.len());
    for (position, attribute) in rule.attributes.iter().enumerate() {
        let field = format!("{prefix}.attributes[{position}]");
        let compiled = compile_attribute(attribute, captures, &field, issues)?;
        match &attribute.value {
            Some(value) => match ctx
                .vocab
                .check_attribute(rule.produces, &attribute.name, value)
            {
                Some(code @ PackIssueCode::UnknownAttribute) => {
                    issues.warn(code, Some(format!("{field}.name")))
                }
                Some(code) => issues.warn(code, Some(format!("{field}.value"))),
                None => {}
            },
            None => {
                if ctx
                    .vocab
                    .check_attribute(rule.produces, &attribute.name, "")
                    == Some(PackIssueCode::UnknownAttribute)
                {
                    issues.warn(
                        PackIssueCode::UnknownAttribute,
                        Some(format!("{field}.name")),
                    );
                }
            }
        }
        attributes.push(compiled);
    }

    let mut nested = Vec::with_capacity(rule.nested.len());
    for (position, mention) in rule.nested.iter().enumerate() {
        let field = format!("{prefix}.nested[{position}]");
        let Some(main) = captures.main else {
            issues.error(PackIssueCode::ValueGroupMissing, format!("{field}.group"));
            return None;
        };
        let Some(group) = capture_index(&main.regex, &mention.group) else {
            issues.error(PackIssueCode::ValueGroupMissing, format!("{field}.group"));
            return None;
        };
        let Some(produces) = rule.produces else {
            issues.error(PackIssueCode::IncompatibleNested, format!("{field}.type"));
            return None;
        };
        if !nested_compatible(produces, mention.entity_type, mention.relation) {
            issues.error(PackIssueCode::IncompatibleNested, format!("{field}.type"));
            return None;
        }
        let mut nested_attributes = Vec::with_capacity(mention.attributes.len());
        for (at, attribute) in mention.attributes.iter().enumerate() {
            let at_field = format!("{field}.attributes[{at}]");
            let compiled = compile_attribute(attribute, captures, &at_field, issues)?;
            match &attribute.value {
                Some(value) => match ctx.vocab.check_attribute(
                    Some(mention.entity_type),
                    &attribute.name,
                    value,
                ) {
                    Some(code @ PackIssueCode::UnknownAttribute) => {
                        issues.warn(code, Some(format!("{at_field}.name")))
                    }
                    Some(code) => issues.warn(code, Some(format!("{at_field}.value"))),
                    None => {}
                },
                None => {
                    if ctx
                        .vocab
                        .check_attribute(Some(mention.entity_type), &attribute.name, "")
                        == Some(PackIssueCode::UnknownAttribute)
                    {
                        issues.warn(
                            PackIssueCode::UnknownAttribute,
                            Some(format!("{at_field}.name")),
                        );
                    }
                }
            }
            nested_attributes.push(compiled);
        }
        nested.push(CompiledNested {
            entity_type: mention.entity_type,
            group,
            nested_rel: nested_rel_name(mention.relation),
            attributes: nested_attributes,
        });
    }

    for (position, validator) in rule.validators.iter().enumerate() {
        if !validator_compatible(rule.produces, validator) {
            issues.error(
                PackIssueCode::IncompatibleValidator,
                format!("{prefix}.validators[{position}]"),
            );
            return None;
        }
    }

    let context = rule
        .context
        .as_ref()
        .map(|context| compile_context(context, ctx, rule_index));
    // 必需词没登记进门控（模式总数到上限）：这条规则不进门控，每个块都跑。
    if context.as_ref().is_some_and(|(_, registered)| !registered) {
        gate = RuleGate::None;
    }
    let context = context.map(|(compiled, _)| compiled);

    if rule.examples.positive.is_empty() || rule.examples.negative.is_empty() {
        issues.warn(PackIssueCode::MissingSamples, None);
    }
    for tag in &rule.tags {
        if let Some(code) = ctx.vocab.check_tag(tag) {
            issues.warn(code, Some(format!("{prefix}.tags")));
        }
    }

    Some(CompiledRule {
        index: rule_index,
        reference: reference.to_string(),
        pack_version: ctx.pack_version.to_string(),
        produces: rule.produces,
        tags: rule.tags.clone(),
        matcher,
        validators: rule.validators.clone(),
        context,
        attributes,
        nested,
        bind_siblings: rule.bind_siblings.clone(),
        exclude,
        confidence: rule
            .confidence
            .map_or(DEFAULT_CONFIDENCE, |value| value as f32),
        max_len: rule.max_len.map_or(DEFAULT_MAX_LEN, |len| len as usize),
        enabled: false,
        declares_partial: rule.attributes.iter().any(|attribute| {
            attribute.name == "partial" && attribute.value.as_deref() == Some("true")
        }),
        gate,
        examples: rule.examples.clone(),
    })
}

pub(crate) fn nested_rel_name(relation: NestedRelation) -> &'static str {
    match relation {
        NestedRelation::PartOf => "part_of",
        NestedRelation::PointsTo => "points_to",
        NestedRelation::ServedBy => "served_by",
    }
}

/// 为一个 keywords 词典合成一条规则（引用 `dict/<词典 ID>`）：词条进自动机，产出类型取词典头，
/// 没有校验器，所以置信度是 0.5 − 0.1。
fn synthesize_dictionary(
    id: &str,
    dictionary: &Dictionary,
    rule_index: usize,
    ctx: &mut PackContext<'_>,
    report: &mut LoadReport,
) -> Option<CompiledRule> {
    let reference = format!("dict/{id}");
    let mut issues = RuleIssues {
        rule_id: &reference,
        errors: &mut report.errors,
        warnings: &mut report.warnings,
        failed: false,
    };
    let compiled = compile_keywords(
        &[],
        Some(dictionary),
        dictionary.case_insensitive,
        dictionary.whole_word,
        dictionary.produces,
        "entries",
        ctx,
        rule_index,
        &mut issues,
    );
    let (keywords, gate) = compiled?;
    Some(CompiledRule {
        index: rule_index,
        reference,
        pack_version: dictionary.version.clone(),
        produces: dictionary.produces,
        tags: Vec::new(),
        matcher: CompiledMatcher::Keywords(keywords),
        validators: Vec::new(),
        context: None,
        attributes: Vec::new(),
        nested: Vec::new(),
        bind_siblings: Vec::new(),
        exclude: Vec::new(),
        confidence: DEFAULT_CONFIDENCE,
        max_len: DEFAULT_MAX_LEN,
        enabled: false,
        declares_partial: false,
        gate,
        examples: Examples::default(),
    })
}

/// 编译规则集。
pub(crate) fn compile(input: RulesetInput<'_>) -> (Compiled, LoadReport) {
    let mut report = LoadReport::default();
    let vocab = Vocab::from_contract(input.vocabulary);
    let dictionaries = select_dictionaries(&input.dictionaries);
    let referenced: HashSet<&str> = input
        .packs
        .iter()
        .flat_map(|(pack, _)| pack.rules.iter())
        .filter_map(|rule| match &rule.matcher {
            Matcher::Keywords {
                dictionary: Some(id),
                ..
            } => Some(id.as_str()),
            _ => None,
        })
        .collect();

    let mut rules: Vec<CompiledRule> = Vec::new();
    let mut packs: Vec<PackInfo> = Vec::new();
    let mut gate = GateBuilder::default();
    let mut ungated: BTreeSet<String> = BTreeSet::new();
    let mut example_ranges: Vec<clairmap_contracts::rulepack::ExampleRange> = Vec::new();
    let mut fingerprint_packs: Vec<(String, String, [u8; 32])> = Vec::new();
    let mut yara_count = 0usize;
    let mut yara_bytes = 0usize;
    let mut seen_packs: HashSet<&str> = HashSet::new();

    for (pack, origin) in &input.packs {
        if !seen_packs.insert(pack.id.as_str()) {
            continue;
        }
        // 冒用保留的 `clairmap.` 前缀（裁决 V7）：整包跳过。
        if let PackOrigin::Imported { signed: false } = origin
            && pack.id.starts_with("clairmap.")
        {
            report.errors.push(PackIssue {
                code: PackIssueCode::ReservedNamespace,
                rule: None,
                field: Some("id".into()),
                line: None,
            });
            continue;
        }
        let limits = match origin {
            PackOrigin::Builtin => LoadLimits::BUILTIN,
            PackOrigin::Imported { .. } => input.limits_user,
        };
        let pack_disabled = input.disabled.contains(&pack.id);
        if !pack_disabled {
            example_ranges.extend(pack.example_ranges.iter().cloned());
            fingerprint_packs.push((pack.id.clone(), pack.version.clone(), struct_digest(pack)));
        }
        let mut rule_indices = Vec::with_capacity(pack.rules.len());
        for (index, rule) in pack.rules.iter().enumerate() {
            let rule_index = rules.len();
            let reference = format!("{}/{}", pack.id, rule.id);
            let running = !pack_disabled && rule.enabled && !input.disabled.contains(&reference);
            let mut ctx = PackContext {
                pack_version: &pack.version,
                builtin: matches!(origin, PackOrigin::Builtin),
                limits: &limits,
                dictionaries: &dictionaries,
                vocab: &vocab,
                gate: &mut gate,
                running,
                yara_count: &mut yara_count,
                yara_bytes: &mut yara_bytes,
            };
            let mut issues = RuleIssues {
                rule_id: &rule.id,
                errors: &mut report.errors,
                warnings: &mut report.warnings,
                failed: false,
            };
            let Some(mut compiled) =
                compile_rule(rule, index, &reference, &mut ctx, rule_index, &mut issues)
            else {
                continue;
            };
            compiled.enabled = running;
            if matches!(compiled.gate, RuleGate::None) && compiled.scans_text() {
                ungated.insert(reference);
            }
            rule_indices.push(rule_index);
            rules.push(compiled);
        }
        packs.push(PackInfo {
            id: pack.id.clone(),
            rules: rule_indices,
        });
    }

    // 关键词词典合成规则：每个没被规则引用的 keywords 词典一条（`dict/<词典 ID>`），按词典 ID 排序。
    for (id, dictionary) in &dictionaries {
        if dictionary.kind != DictionaryKind::Keywords || referenced.contains(id.as_str()) {
            continue;
        }
        let rule_index = rules.len();
        let running = !input.disabled.contains(&format!("dict/{id}"));
        let user_limits = input.limits_user;
        let mut ctx = PackContext {
            pack_version: &dictionary.version,
            builtin: false,
            limits: &user_limits,
            dictionaries: &dictionaries,
            vocab: &vocab,
            gate: &mut gate,
            running,
            yara_count: &mut yara_count,
            yara_bytes: &mut yara_bytes,
        };
        if let Some(mut rule) =
            synthesize_dictionary(id, dictionary, rule_index, &mut ctx, &mut report)
        {
            rule.enabled = running;
            if matches!(rule.gate, RuleGate::None) {
                ungated.insert(rule.reference.clone());
            }
            packs.push(PackInfo {
                id: id.clone(),
                rules: vec![rule_index],
            });
            rules.push(rule);
        }
    }

    let always: Vec<usize> = rules
        .iter()
        .filter(|rule| rule.scans_text() && matches!(rule.gate, RuleGate::None))
        .map(|rule| rule.index)
        .collect();
    let gated: Vec<usize> = rules
        .iter()
        .filter(|rule| rule.scans_text() && matches!(rule.gate, RuleGate::Literals))
        .map(|rule| rule.index)
        .collect();
    let key_value: Vec<usize> = rules
        .iter()
        .filter(|rule| matches!(rule.matcher, CompiledMatcher::KeyValue(_)))
        .map(|rule| rule.index)
        .collect();
    let mut yara: Vec<YaraRuleRef> = rules
        .iter()
        .filter(|rule| rule.enabled && matches!(rule.matcher, CompiledMatcher::Yara(_)))
        .map(|rule| match &rule.matcher {
            CompiledMatcher::Yara(source) => YaraRuleRef {
                reference: rule.reference.clone(),
                pack_version: rule.pack_version.clone(),
                tags: rule.tags.clone(),
                source: source.to_string(),
            },
            _ => unreachable!("只对 YARA 规则调用"),
        })
        .collect();
    yara.sort_by(|a, b| a.reference.cmp(&b.reference));

    let mut max_stitch = DEFAULT_MAX_LEN;
    for rule in &rules {
        if rule.enabled && matches!(rule.matcher, CompiledMatcher::Regex(_)) {
            max_stitch = max_stitch.max(rule.max_len);
        }
    }

    // 实际生效的停用项（整包，或确实存在的规则）。
    let effective_disabled: Vec<String> = input
        .disabled
        .iter()
        .filter(|entry| {
            packs.iter().any(|pack| &pack.id == *entry)
                || rules.iter().any(|rule| &rule.reference == *entry)
        })
        .cloned()
        .collect();

    // 门控自动机建不起来（不该发生）：所有规则都当没有可用的字面量，逐块扫描，宁可慢不可漏。
    let gate = gate.build();
    if gate.is_none() {
        for rule in &mut rules {
            if matches!(rule.gate, RuleGate::Literals) && rule.scans_text() {
                ungated.insert(rule.reference.clone());
            }
            rule.gate = RuleGate::None;
        }
    }

    let fingerprint = fingerprint(&FingerprintInput {
        packs: fingerprint_packs,
        disabled: effective_disabled,
        dictionaries: dictionaries.values().map(dictionary_part).collect(),
        registry: input.registry.as_ref().map(registry_part),
        vocabulary: vocabulary_part(input.vocabulary),
    });
    report.ungated_rules = ungated.into_iter().collect();

    let has_keywords = always
        .iter()
        .chain(&gated)
        .any(|&index| matches!(rules[index].matcher, CompiledMatcher::Keywords(_)));

    // 没有门控的正则规则合成一个多模式自动机，只当预筛（裁决 V4 不用它做门控，是因为它给不出位置；
    // 这里位置与捕获组仍由各条规则自己的正则给出）。`$`、`\b` 这类边界在拼接文本的截断处成立与否取决于截断
    // 长度，所以每条规则只信按它自己的 `max_len` 接好的文本上的预筛结果：按拼接长度分组，每组各过一遍。
    // 大小限额按“每条的限额 × 条数”算，与逐条编译占的内存同量级；建不起来（不该发生）就不用预筛，照旧逐条扫。
    let ungated_rules: Vec<usize> = always
        .iter()
        .copied()
        .filter(|&index| matches!(rules[index].matcher, CompiledMatcher::Regex(_)))
        .collect();
    let mut ungated_set = None;
    let mut ungated_groups = Vec::new();
    if ungated_rules.len() >= 2 {
        let patterns: Vec<&str> = ungated_rules
            .iter()
            .filter_map(|&index| match &rules[index].matcher {
                CompiledMatcher::Regex(regex) => Some(regex.pattern.as_ref()),
                _ => None,
            })
            .collect();
        let count = patterns.len();
        ungated_set = regex::RegexSetBuilder::new(patterns)
            .size_limit(
                LoadLimits::BUILTIN
                    .regex_size_limit
                    .max(input.limits_user.regex_size_limit)
                    .saturating_mul(count),
            )
            .dfa_size_limit(
                LoadLimits::BUILTIN
                    .dfa_size_limit
                    .max(input.limits_user.dfa_size_limit)
                    .saturating_mul(count),
            )
            .nest_limit(
                LoadLimits::BUILTIN
                    .nest_limit
                    .max(input.limits_user.nest_limit),
            )
            .build()
            .ok();
        if ungated_set.is_some() {
            let mut by_len: BTreeMap<usize, Vec<bool>> = BTreeMap::new();
            for (position, &index) in ungated_rules.iter().enumerate() {
                by_len
                    .entry(rules[index].max_len)
                    .or_insert_with(|| vec![false; count])[position] = true;
            }
            ungated_groups = by_len.into_iter().collect();
        }
    }

    let compiled = Compiled {
        rules,
        packs,
        gate,
        ungated_set,
        ungated_rules,
        ungated_groups,
        always,
        gated,
        key_value,
        examples: ExampleRanges::build(example_ranges.iter()),
        yara_digest: super::fingerprint::yara_digest(&yara),
        yara,
        fingerprint,
        max_stitch,
        has_keywords,
    };
    (compiled, report)
}

/// 给会话用的门控位图：每个规则两位。
impl Compiled {
    pub(crate) fn new_hits(&self) -> GateHits {
        GateHits::new(self.rules.len())
    }
}
