//! 规则集的编译（ADR-0039 D96；裁决 V2–V5）：规则包、词典、词表 → 编译好的规则、门控自动机、示例值、指纹。
//!
//! 一个包里某条规则有问题时只跳过那一条，问题全部记进 [`LoadReport`]；包级的问题（冒用 `clairmap.` 前缀）
//! 跳过整个包。停用的规则照常编译（`rule test` 与样例要用），只是不参与抽取。
//!
//! 加载时检查（规则级，有问题的那条规则不加载）：
//!
//! - 正则的写法（[`StyleProblem`]）：Unicode 词边界一律是错误；Unicode 的 `\d \w \s` 与不带上界的 `.* .+`
//!   内置包是错误、用户包是告警（裁决 V2）；
//! - 限额：正则长度、关键词数与长度、YARA 源码大小（裁决 V3），用户包另有**编译结果的预算**：包里全部正则编译后
//!   占的内存（`memory_usage`）合计不超过 [`LoadLimits::max_compiled_bytes`]，超过单条 `size_limit` 被拒的正则按 `size_limit`
//!   记账；超了从那条正则起不再编译、整包不加载（一条 `pack_over_budget`，不带规则 ID；`size_limit` 只管单个 NFA，字面量多的
//!   正则实际常驻是它的好几倍，嵌套的有界重复更是几十个字节的源码就编出上 MiB，文件与条数的限额管不住）；
//! - 命名捕获组存在（`value_group`、`attributes.group`、`nested.group`）；
//! - 校验器与 `produces` 相容、嵌套类型与主提及相容；
//! - 字段之间的配合与取值范围（契约文档里写明、Schema 表达不了的）。
//!   同级绑定端点问题都记进加载报告并继续编译单条规则；内置包记错误，用户包只记告警。能映射到本体配对关系的
//!   同级绑定仍由仲裁映射，不能映射的按原有父链端点检查处理。
//!
//! 只告警的：缺正样例或负样例、词表之外的属性名 / 取值 / 标签、用户包的正则写法。
//!
//! 一条正则只解析一次：[`parse_pattern`] 给出的语法树与 HIR 由写法检查、门控字面量、预筛分析与编译共用，
//! 编译走 `regex-automata` 的 meta 引擎（`regex` crate 内部就是它，编译选项按 `regex` 的缺省对齐，匹配语义不变）。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use clairmap_contracts::dictionary::{Dictionary, DictionaryKind};
use clairmap_contracts::ontology::{AttributePair, EntityType};
use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode};
use clairmap_contracts::rulepack::{
    ContextBoost, ExampleMethod, Examples, Matcher, NestedRelation, RelaxLevel, Rule,
    RuleAttribute, RulePack,
};
use clairmap_contracts::worker::YARA_SOURCES_MAX;

use super::examples::ExampleRanges;
use super::fingerprint::{
    FingerprintInput, dictionary_part, fingerprint, registry_part, vocabulary_part,
};
use super::gate::{GateBuilder, GateHits};
use super::rule::{
    AttributeSource, BuildError, CompiledAttribute, CompiledContext, CompiledKeyValue,
    CompiledKeywords, CompiledNested, CompiledRegex, DEFAULT_CONFIDENCE, DEFAULT_MAX_LEN,
    DescriptionGroups, KEYWORD_SHARD_PATTERNS, Regex, build_from_hir, capture_index,
};
use super::util::key_last_segment;
use super::{Compiled, PackInfo, RulesetInput, YaraRuleRef};
use crate::dict::select_dictionaries;
use crate::engine::normalize::normalize_term;
use crate::engine::rule::{CompiledRule, Matcher as CompiledMatcher, RuleGate};
use crate::pack::{
    LoadLimits, LoadReport, MAX_GATE_LITERALS, MIN_LITERAL_BYTES, PackOrigin, Parsed, StyleProblem,
    check_style, nested_compatible, parse_pattern, required_literals, static_rule_issues,
    struct_digest, validator_compatible,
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
    /// 这个包到目前为止编译出来的正则占的内存（字节；规则的正则与示例值的正则都算）。
    compiled_bytes: &'a mut usize,
    /// 这个包的编译结果预算已经用完：后面的规则不再编译，整个包不加载（见 [`compile`]）。
    budget_exhausted: bool,
}

// 词典的按 ID 去重（同 ID 版本高者生效）在 `crate::dict::select_dictionaries`（s8-b2：两级词典的装配也用它）。

/// 解析一个规则的正则：长度限额、写法检查、解析（语法树与 HIR 各一次）。`style` 为假时不做写法检查
/// （排除模式与示例值的正则只对抽出来的值跑，不扫块）。有任何问题时记进 `issues` 并返回 `None`。
fn parse_regex<'p>(
    pattern: &'p str,
    field: &str,
    style: bool,
    ctx: &PackContext<'_>,
    issues: &mut RuleIssues<'_>,
) -> Option<Parsed<'p>> {
    if pattern.len() > ctx.limits.max_pattern_bytes {
        issues.error(PackIssueCode::PatternTooLong, field.to_string());
        return None;
    }
    let Some(parsed) = parse_pattern(pattern, ctx.limits.nest_limit) else {
        issues.error(PackIssueCode::RegexInvalid, field.to_string());
        return None;
    };
    if style {
        let report = check_style(&parsed);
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
    Some(parsed)
}

/// 编译一条已经解析好的正则，并把编译结果占的内存记进这个包的预算。
///
/// 超过单条的 `size_limit` 是规则级的 `regex_too_big`，只跳过那一条，并按 `size_limit` 记账（[`charge_budget`]）；把包的预算用完
/// 是包级的问题：记一条不带规则 ID 的 `pack_over_budget`（字段指向这条正则），从这条起这个包不再编译、整包不加载（[`compile`]）。
fn build_regex(
    parsed: &Parsed<'_>,
    field: &str,
    ctx: &mut PackContext<'_>,
    issues: &mut RuleIssues<'_>,
) -> Option<Regex> {
    let regex = match build_from_hir(&parsed.hir, ctx.limits) {
        Ok(regex) => regex,
        Err(error) => {
            issues.error(error.code(), field.to_string());
            if error == BuildError::TooBig
                && !charge_budget(ctx.limits.regex_size_limit, field, ctx, issues.errors)
            {
                issues.failed = true;
            }
            return None;
        }
    };
    if !charge_budget(regex.memory_usage(), field, ctx, issues.errors) {
        issues.failed = true;
        return None;
    }
    Some(regex)
}

/// 把 `bytes` 记进这个包的编译结果预算；预算用完时记一条不带规则 ID 的 `pack_over_budget`（字段是 `field`）并返回假。
///
/// 编译成功的按 `memory_usage` 记。超过单个 NFA 的 `size_limit` 被拒的按 `size_limit` 记：它被拒之前已花了构建的时间
/// （Linux 测试机上几毫秒一条）。`exclude` 的条数没有单独的上限，不记这些失败就得逐条编译并拒掉它们。
fn charge_budget(
    bytes: usize,
    field: &str,
    ctx: &mut PackContext<'_>,
    errors: &mut Vec<PackIssue>,
) -> bool {
    *ctx.compiled_bytes += bytes;
    if *ctx.compiled_bytes > ctx.limits.max_compiled_bytes {
        ctx.budget_exhausted = true;
        errors.push(PackIssue {
            code: PackIssueCode::PackOverBudget,
            rule: None,
            field: Some(field.to_string()),
            line: None,
        });
        return false;
    }
    true
}

/// 用户包 `example_ranges` 里一条正则的编译结果。
enum ExampleBuild {
    /// 编译成功。
    Built(Regex),
    /// 这一项跳过（告警已经记进报告）。
    Skipped,
    /// 包的预算用完（错误已经记进报告）：整包不加载。
    Exhausted,
}

/// 编译用户包 `example_ranges` 里的一条正则（示例值的整串匹配）：与规则的正则同一套单条限额与预算。
/// 编不过、超长、超过 `size_limit` 只告警、跳过这一项（示例值只影响置信度，不值得为它拒绝整包）；预算用完时与规则一样
/// 整包不加载。告警与错误都是包级的（不带规则 ID），字段指向这一项。
fn build_example_regex(
    range: &clairmap_contracts::rulepack::ExampleRange,
    position: usize,
    ctx: &mut PackContext<'_>,
    report: &mut LoadReport,
) -> ExampleBuild {
    let field = format!("example_ranges[{position}].value");
    let skipped = |code, report: &mut LoadReport| {
        report.warnings.push(PackIssue {
            code,
            rule: None,
            field: Some(field.clone()),
            line: None,
        });
        ExampleBuild::Skipped
    };
    let pattern = format!(r"\A(?:{})\z", range.value);
    if pattern.len() > ctx.limits.max_pattern_bytes {
        return skipped(PackIssueCode::PatternTooLong, report);
    }
    let Some(parsed) = parse_pattern(&pattern, ctx.limits.nest_limit) else {
        return skipped(PackIssueCode::RegexInvalid, report);
    };
    match build_from_hir(&parsed.hir, ctx.limits) {
        Ok(regex) => {
            if charge_budget(regex.memory_usage(), &field, ctx, &mut report.errors) {
                ExampleBuild::Built(regex)
            } else {
                ExampleBuild::Exhausted
            }
        }
        Err(error) => {
            if error == BuildError::TooBig
                && !charge_budget(ctx.limits.regex_size_limit, &field, ctx, &mut report.errors)
            {
                ExampleBuild::Exhausted
            } else {
                skipped(error.code(), report)
            }
        }
    }
}

/// 命名捕获组在哪条正则里：主正则（正则规则的匹配器，键值规则的值正则），键值规则另有键路径的正则。
#[derive(Clone, Copy)]
struct Captures<'a> {
    main: Option<&'a CompiledRegex>,
    key: Option<&'a Regex>,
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
    if super::xref::is_internal(&attribute.name) {
        issues.error(PackIssueCode::Schema, format!("{field}.name"));
        return None;
    }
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
    let (compiled, patterns) = CompiledContext::new(context);
    let mut registered = true;
    if compiled.required > 0 {
        let words: Vec<Vec<u8>> = patterns[..compiled.required]
            .iter()
            .map(|word| word.as_bytes().to_vec())
            .collect();
        registered = ctx.gate.add(rule_index, &words, true);
    }
    (compiled, registered)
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
        let sibling_endpoint = issue
            .field
            .as_deref()
            .is_some_and(|field| field.contains(".bind_siblings["));
        if sibling_endpoint && !ctx.builtin {
            issues.warnings.push(issue);
        } else {
            issues.failed = true;
            issues.errors.push(issue);
        }
    }
    let prefix = format!("rules[{index}]");
    // 放宽规则只产出单条待判断提及，不直接给文档打标签或建立绑定、父子关系。
    if rule.relax_level.unwrap_or_default() != RelaxLevel::L0 {
        for (unsupported, field) in [
            (rule.produces.is_none(), "produces"),
            (!rule.tags.is_empty(), "tags"),
            (matches!(rule.matcher, Matcher::Yara { .. }), "matcher"),
            (!rule.nested.is_empty(), "nested"),
            (!rule.bind_siblings.is_empty(), "bind_siblings"),
        ] {
            if unsupported {
                issues.error(PackIssueCode::Schema, format!("{prefix}.{field}"));
            }
        }
        if issues.failed {
            return None;
        }
    }
    let mut gate = RuleGate::None;
    let matcher: CompiledMatcher = match &rule.matcher {
        Matcher::Regex {
            pattern,
            value_group,
        } => {
            let field = format!("{prefix}.matcher.pattern");
            let parsed = parse_regex(pattern, &field, true, ctx, issues)?;
            let regex = build_regex(&parsed, &field, ctx, issues)?;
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
            let literals = match super::common_forms::Form::of(reference).filter(|_| ctx.builtin) {
                Some(form) => Some(
                    form.gate_literals()
                        .iter()
                        .map(|literal| literal.as_bytes().to_vec())
                        .collect(),
                ),
                None => required_literals(&parsed),
            };
            match literals {
                Some(literals) if ctx.gate.add(rule_index, &literals, false) => {
                    gate = RuleGate::Literals
                }
                _ => gate = RuleGate::None,
            }
            let analysis = super::prefilter::analyze(&parsed.hir);
            CompiledMatcher::Regex(CompiledRegex {
                regex,
                whole_value: value_group.is_none_or(|group| analysis.whole_capture == Some(group)),
                mandatory: analysis.mandatory,
                value_group,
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
            let mut key_regex: Option<Regex> = None;
            let mut value: Option<CompiledRegex> = None;
            if let Some(pattern) = key_pattern {
                let field = format!("{prefix}.matcher.key_pattern");
                let parsed = parse_regex(pattern, &field, true, ctx, issues)?;
                key_regex = Some(build_regex(&parsed, &field, ctx, issues)?);
            }
            if let Some(pattern) = value_pattern {
                let field = format!("{prefix}.matcher.value_pattern");
                let parsed = parse_regex(pattern, &field, true, ctx, issues)?;
                let regex = build_regex(&parsed, &field, ctx, issues)?;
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
                let analysis = super::prefilter::analyze(&parsed.hir);
                value = Some(CompiledRegex {
                    regex,
                    whole_value: value_group
                        .is_none_or(|group| analysis.whole_capture == Some(group)),
                    mandatory: analysis.mandatory,
                    value_group,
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
        let field = format!("{prefix}.exclude[{position}]");
        let parsed = parse_regex(pattern, &field, false, ctx, issues)?;
        exclude.push(build_regex(&parsed, &field, ctx, issues)?);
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
    let describes = if let Some(spec) = &rule.describes {
        let CompiledMatcher::Regex(regex) = &matcher else {
            issues.error(PackIssueCode::Schema, format!("{prefix}.describes"));
            return None;
        };
        if rule.relax_level.unwrap_or_default() != RelaxLevel::L0
            || !rule.produces.is_some_and(EntityType::is_secret)
        {
            issues.error(PackIssueCode::Schema, format!("{prefix}.describes"));
            return None;
        }
        let mut group = |name: &str, field: &str| {
            capture_index(&regex.regex, name).or_else(|| {
                issues.error(
                    PackIssueCode::ValueGroupMissing,
                    format!("{prefix}.describes.{field}"),
                );
                None
            })
        };
        Some(DescriptionGroups {
            target: group(&spec.target_group, "target_group")?,
            class: group(&spec.class_group, "class_group")?,
            purpose: match &spec.purpose_group {
                Some(name) => Some(group(name, "purpose_group")?),
                None => None,
            },
        })
    } else {
        None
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
        describes,
        exclude,
        confidence: rule
            .confidence
            .map_or(DEFAULT_CONFIDENCE, |value| value as f32),
        max_len: rule.max_len.map_or(DEFAULT_MAX_LEN, |len| len as usize),
        min_entropy: rule.min_entropy,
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
        describes: None,
        exclude: Vec::new(),
        confidence: DEFAULT_CONFIDENCE,
        max_len: DEFAULT_MAX_LEN,
        min_entropy: None,
        enabled: false,
        declares_partial: false,
        gate,
        examples: Examples::default(),
    })
}

/// 编译一个精确级别：每级独立记账、门控与去重，放宽层只共享严格层的示例值和词典索引。
pub(crate) fn compile_layer(
    input: &RulesetInput<'_>,
    level: RelaxLevel,
    strict: Option<&Compiled>,
) -> (Compiled, LoadReport) {
    let mut report = LoadReport::default();
    let vocab = Vocab::from_contract(input.vocabulary);
    let dictionaries = select_dictionaries(&input.dictionaries);
    let referenced: HashSet<&str> = if strict.is_none() {
        input
            .packs
            .iter()
            .flat_map(|(pack, _)| pack.rules.iter())
            .filter(|rule| rule.relax_level.unwrap_or_default() == RelaxLevel::L0)
            .filter_map(|rule| match &rule.matcher {
                Matcher::Keywords {
                    dictionary: Some(id),
                    ..
                } => Some(id.as_str()),
                _ => None,
            })
            .collect()
    } else {
        HashSet::new()
    };

    let mut rules: Vec<CompiledRule> = Vec::new();
    let mut packs: Vec<PackInfo> = Vec::new();
    let mut gate = GateBuilder::default();
    let mut ungated: BTreeSet<String> = BTreeSet::new();
    let mut example_ranges: Vec<clairmap_contracts::rulepack::ExampleRange> = Vec::new();
    // 用户包示例值里编译好的正则（内置包的示例值正则不设限额，编译时才建）。
    let mut built_examples: Vec<(EntityType, Regex)> = Vec::new();
    let mut fingerprint_packs: Vec<(String, String, [u8; 32])> = Vec::new();
    let mut yara_count = 0usize;
    let mut yara_bytes = 0usize;
    let mut seen_packs: HashSet<&str> = HashSet::new();

    for (pack, origin) in &input.packs {
        if !seen_packs.insert(pack.id.as_str()) {
            continue;
        }
        let has_rules = pack
            .rules
            .iter()
            .any(|rule| rule.relax_level.unwrap_or_default() == level);
        // 已合法导入的空包也参与旧 L0 指纹；只有新增的纯放宽包才从 L0 跳过。
        let has_examples = strict.is_none() && !pack.example_ranges.is_empty();
        let strict_pack_metadata = has_examples || (strict.is_none() && pack.rules.is_empty());
        if !has_rules && !strict_pack_metadata {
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
        // 用户包有编译结果的预算（内置包不设）：规则的正则与示例值的正则都按它计。
        let budgeted = limits.max_compiled_bytes != usize::MAX;
        // 这个包的规则在规则表里从 `pack_start` 起、依次排在末尾：编译结果预算用完时整包撤回（见下）。
        let pack_start = rules.len();
        let yara_before = (yara_count, yara_bytes);
        let built_examples_start = built_examples.len();
        let mut compiled_bytes = 0usize;
        let mut budget_exhausted = false;
        let mut pack_ungated: Vec<String> = Vec::new();
        let mut rule_indices = Vec::new();
        'rules: for (index, rule) in pack
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.relax_level.unwrap_or_default() == level)
        {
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
                compiled_bytes: &mut compiled_bytes,
                budget_exhausted: false,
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
                if ctx.budget_exhausted {
                    budget_exhausted = true;
                    break 'rules;
                }
                // 这条规则没编成：撤回它在中途已经登记进门控的字面量或必需词。下一条规则用同一个下标，
                // 留着的登记会记到下一条头上；它是最后一条时，块里出现这些字面量就写到门控位图之外。
                gate.truncate(rule_index);
                continue;
            };
            compiled.enabled = running;
            if matches!(compiled.gate, RuleGate::None) && compiled.scans_text() {
                pack_ungated.push(reference);
            }
            rule_indices.push(rule_index);
            rules.push(compiled);
        }
        // 用户包的示例值正则（示例值作用于全部候选，停用的包不贡献）：同一套单条限额与预算，规则之后才编译。
        if !budget_exhausted && !pack_disabled && budgeted && has_examples {
            for (position, range) in pack.example_ranges.iter().enumerate() {
                if range.method != ExampleMethod::Regex {
                    continue;
                }
                let mut ctx = PackContext {
                    pack_version: &pack.version,
                    builtin: false,
                    limits: &limits,
                    dictionaries: &dictionaries,
                    vocab: &vocab,
                    gate: &mut gate,
                    running: false,
                    yara_count: &mut yara_count,
                    yara_bytes: &mut yara_bytes,
                    compiled_bytes: &mut compiled_bytes,
                    budget_exhausted: false,
                };
                match build_example_regex(range, position, &mut ctx, &mut report) {
                    ExampleBuild::Built(regex) => built_examples.push((range.entity_type, regex)),
                    ExampleBuild::Skipped => {}
                    ExampleBuild::Exhausted => {
                        budget_exhausted = true;
                        break;
                    }
                }
            }
        }
        if budget_exhausted {
            // 编译结果的预算用完：整包不加载。已经编译的规则与示例值正则撤掉（规则在这个包里是从 `pack_start` 起依次排在
            // 末尾的），门控里它们的登记与 YARA 的条数、字节额度一并退回；报告里那一条不带规则 ID 的 `pack_over_budget` 说明了位置。
            rules.truncate(pack_start);
            gate.truncate(pack_start);
            built_examples.truncate(built_examples_start);
            yara_count = yara_before.0;
            yara_bytes = yara_before.1;
            continue;
        }
        if !pack_disabled {
            // 示例值里不是正则的项（与内置包的正则项，编译时才建）照常收集；用户包的正则项已经在上面编好。
            if has_examples {
                example_ranges.extend(
                    pack.example_ranges
                        .iter()
                        .filter(|range| range.method != ExampleMethod::Regex || !budgeted)
                        .cloned(),
                );
            }
            ungated.extend(pack_ungated);
            fingerprint_packs.push((
                pack.id.clone(),
                pack.version.clone(),
                layer_digest(pack, level),
            ));
        }
        packs.push(PackInfo {
            id: pack.id.clone(),
            rules: rule_indices,
        });
    }

    // 关键词词典合成规则：每个没被规则引用的 keywords 词典一条（`dict/<词典 ID>`），按词典 ID 排序。
    for (id, dictionary) in &dictionaries {
        if strict.is_some()
            || dictionary.kind != DictionaryKind::Keywords
            || referenced.contains(id.as_str())
        {
            continue;
        }
        let rule_index = rules.len();
        let running = !input.disabled.contains(&format!("dict/{id}"));
        let user_limits = input.limits_user;
        let mut unused_bytes = 0usize;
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
            compiled_bytes: &mut unused_bytes,
            budget_exhausted: false,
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

    let common_forms = rules
        .iter()
        .filter_map(|rule| {
            super::common_forms::Form::of(&rule.reference).map(|form| (rule.index, form))
        })
        .collect();
    let regular_text = |rule: &&CompiledRule| {
        rule.scans_text() && super::common_forms::Form::of(&rule.reference).is_none()
    };
    let always: Vec<usize> = rules
        .iter()
        .filter(regular_text)
        .filter(|rule| matches!(rule.gate, RuleGate::None))
        .map(|rule| rule.index)
        .collect();
    let gated: Vec<usize> = rules
        .iter()
        .filter(regular_text)
        .filter(|rule| matches!(rule.gate, RuleGate::Literals))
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

    // 词典索引与平台注册表（D97 第 1、4 点；s8-b2）：非关键词词典建匹配键索引，注册表的标识格式在这里编译，
    // 有问题的词条或标识跳过那一条并记进报告。引擎只在收尾草稿时读它们加属性（draft.rs），规范值与提及 ID 不读。
    let (examples, dicts) = if let Some(strict) = strict {
        (Arc::clone(&strict.examples), Arc::clone(&strict.dicts))
    } else {
        let (dicts, dict_issues) = crate::dict::build(
            &dictionaries,
            input.registry.as_ref(),
            &vocab,
            &input.limits_user,
        );
        report.errors.extend(dict_issues.errors);
        report.warnings.extend(dict_issues.warnings);
        (
            Arc::new(ExampleRanges::build(example_ranges.iter(), built_examples)),
            Arc::new(dicts),
        )
    };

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

    // 没有门控的正则规则逐块跑预筛（见 `prefilter` 模块）：块里缺了某条规则的必需部分就不跑它。
    let ungated_rules: Vec<usize> = always
        .iter()
        .copied()
        .filter(|&index| {
            matches!(rules[index].matcher, CompiledMatcher::Regex(_))
                && matches!(&rules[index].matcher, CompiledMatcher::Regex(regex) if !regex.mandatory.is_empty())
        })
        .collect();

    let compiled = Compiled {
        level,
        rules,
        packs,
        gate,
        ungated_rules,
        always,
        gated,
        key_value,
        common_forms,
        examples,
        yara_digest: super::fingerprint::yara_digest(&yara),
        yara,
        fingerprint,
        max_stitch,
        has_keywords,
        dicts,
    };
    (compiled, report)
}

/// 结构摘要只覆盖本级规则。显式 L0 与省略 L0 等价；签名仍覆盖原始完整结构。
fn layer_digest(pack: &RulePack, level: RelaxLevel) -> [u8; 32] {
    if level == RelaxLevel::L0 && pack.rules.iter().all(|rule| rule.relax_level.is_none()) {
        return struct_digest(pack);
    }
    let rules = pack
        .rules
        .iter()
        .filter(|rule| rule.relax_level.unwrap_or_default() == level)
        .cloned()
        .map(|mut rule| {
            if level == RelaxLevel::L0 {
                rule.relax_level = None;
            }
            rule
        })
        .collect();
    struct_digest(&RulePack {
        format_version: pack.format_version,
        id: pack.id.clone(),
        name: pack.name.clone(),
        version: pack.version.clone(),
        min_engine: pack.min_engine,
        description: pack.description.clone(),
        rules,
        example_ranges: if level == RelaxLevel::L0 {
            pack.example_ranges.clone()
        } else {
            Vec::new()
        },
        signature: None,
    })
}

/// 给会话用的门控位图：每个规则两位。
impl Compiled {
    pub(crate) fn new_hits(&self) -> GateHits {
        GateHits::new(self.rules.len())
    }
}
