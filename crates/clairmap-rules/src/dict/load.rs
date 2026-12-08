//! 词典的解析、限额与加载时检查（ADR-0039 D97 第 1、3 点；EXT-013）。
//!
//! 与规则包一样分两层：[`parse_dictionary`] 做**词典级**检查（文件大小、TOML 语法、契约 Schema、格式版本、ID 形态），
//! 任何一项不过整个词典不加载；[`check_dictionary`] 做**词条级**检查，有问题的那一**条词条**不进索引，问题记进报告。
//!
//! 限额：用户词典文件 ≤ 8 MiB、词条 ≤ 50 万个、单个词条 ≤ 256 字节；内置词典不设上限（测试强制零错误）。
//! `keywords` 词典的词条限额与属性词表检查在引擎合成关键词规则时做（[`crate::engine::compile`]），这里不重复报。
//!
//! 只告警的：`keywords` 以外的词典写了 `produces` / `category`（没有意义）、重复的词条、词表之外的属性名与取值
//! （EXT-013：拼写错误在加载时告警）、`keywords` 词条的 `value`（合成规则不用它）。
//!
//! 问题一律用契约的 [`PackIssue`] 表示：只有代码与位置（词典 ID、字段、行号），不带词条内容（LOG-004：
//! 弱口令表的词条是口令）。

use clairmap_contracts::dictionary::{DICTIONARY_VERSION, DictEntry, Dictionary, DictionaryKind};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode};

use super::suffix::{SuffixSource, parse_rule};
use crate::pack::is_pack_id;
use crate::vocab::Vocab;

/// 加载用户词典时的限额（ADR-0039 D96 第 4 点的词典部分）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DictLimits {
    /// 词典文件的字节数上限。
    pub max_dict_bytes: usize,
    /// 词条数上限（`keywords` 词典另受关键词规则的关键词数上限约束）。
    pub max_entries: usize,
    /// 单个词条（`key`）的字节数上限。
    pub max_key_bytes: usize,
}

impl DictLimits {
    /// 内置词典的限额：不设上限（随程序内嵌，测试强制零错误）。
    pub const BUILTIN: Self = Self {
        max_dict_bytes: usize::MAX,
        max_entries: usize::MAX,
        max_key_bytes: usize::MAX,
    };

    /// 用户词典的限额：文件 ≤ 8 MiB、词条 ≤ 50 万个、单个词条 ≤ 256 字节。
    pub const USER: Self = Self {
        max_dict_bytes: 8 << 20,
        max_entries: 500_000,
        max_key_bytes: 256,
    };
}

/// 词典 ID 允许的最大长度。
const DICT_ID_MAX_CHARS: usize = 128;

/// 解析一个词典：词典级检查（大小限额、TOML 语法、契约 Schema、格式版本、ID 形态）。
/// 问题用契约的 [`PackIssue`] 表示：只有代码与位置，语法与 Schema 错误带行号。
pub fn parse_dictionary(text: &str, limits: &DictLimits) -> Result<Dictionary, PackIssue> {
    if text.len() > limits.max_dict_bytes {
        return Err(issue(PackIssueCode::TooLarge));
    }
    if let Err(error) = toml::from_str::<toml::Table>(text) {
        return Err(with_line(issue(PackIssueCode::Syntax), text, error.span()));
    }
    let dictionary: Dictionary = toml::from_str(text)
        .map_err(|error| with_line(issue(PackIssueCode::Schema), text, error.span()))?;
    if dictionary.format_version != DICTIONARY_VERSION {
        return Err(field_issue(
            PackIssueCode::Schema,
            Some(&dictionary.id),
            "format_version",
        ));
    }
    if dictionary.id.is_empty()
        || dictionary.id.len() > DICT_ID_MAX_CHARS
        || !is_pack_id(&dictionary.id)
    {
        return Err(field_issue(
            PackIssueCode::Schema,
            Some(&dictionary.id),
            "id",
        ));
    }
    if dictionary.version.trim().is_empty() || dictionary.name.trim().is_empty() {
        return Err(field_issue(
            PackIssueCode::Schema,
            Some(&dictionary.id),
            if dictionary.version.trim().is_empty() {
                "version"
            } else {
                "name"
            },
        ));
    }
    Ok(dictionary)
}

/// 词典级加载问题：`errors` 里的词条不进索引，`warnings` 不影响。
#[derive(Debug, Default)]
pub(crate) struct DictionaryIssues {
    pub(crate) errors: Vec<PackIssue>,
    pub(crate) warnings: Vec<PackIssue>,
}

impl DictionaryIssues {
    fn error(&mut self, dictionary: &Dictionary, code: PackIssueCode, field: String) {
        self.errors.push(PackIssue {
            code,
            rule: Some(dictionary.id.clone()),
            field: Some(field),
            line: None,
        });
    }

    fn warn(&mut self, dictionary: &Dictionary, code: PackIssueCode, field: String) {
        self.warnings.push(PackIssue {
            code,
            rule: Some(dictionary.id.clone()),
            field: Some(field),
            line: None,
        });
    }
}

/// 词条级检查（ADR-0039 D97 第 1、3 点；EXT-013）。返回有问题的词条的下标（调用方不把它们放进索引）与问题清单。
///
/// - 限额：词条数（`keywords` 除外）、单个词条的字节数；
/// - 词条的写法：公共后缀与内部后缀要像后缀规则（`co.uk`、`*.ck`、`!www.ck`），平台自有域名要像域名，其余非空即可；
/// - 重复的词条（忽略大小写的词典按小写比较）只告警；
/// - 词条附带的属性在词表里吗（只告警）：`keywords` 用词典头上的 `produces`，其余按用途对应一个类型
///   （弱口令 → `credential`、产品别名 → `product`、敏感路径 → `file_path`、地区 → `address`、
///   域名类 → `domain`、威胁对象 → `threat_entity`）。
pub(crate) fn check_dictionary(
    dictionary: &Dictionary,
    vocab: &Vocab,
    limits: &DictLimits,
) -> (Vec<usize>, DictionaryIssues) {
    let mut issues = DictionaryIssues::default();
    if dictionary.kind != DictionaryKind::Keywords {
        if dictionary.produces.is_some() {
            issues.warn(dictionary, PackIssueCode::Schema, "produces".to_string());
        }
        if dictionary.category.is_some() {
            issues.warn(dictionary, PackIssueCode::Schema, "category".to_string());
        }
        if dictionary.entries.len() > limits.max_entries {
            issues.error(
                dictionary,
                PackIssueCode::TooManyTerms,
                "entries".to_string(),
            );
        }
    } else if dictionary.produces.is_none() {
        // 合成的关键词规则没有产出类型也没有标签，命中后什么都不会留下。
        issues.warn(dictionary, PackIssueCode::Schema, "produces".to_string());
    }
    let mut scan = EntryScan::default();
    for (position, entry) in dictionary.entries.iter().enumerate() {
        check_entry(
            dictionary,
            entry,
            position,
            vocab,
            limits,
            &mut issues,
            &mut scan,
        );
    }
    (scan.bad, issues)
}

/// 词条检查中累积的状态：见过的词条（判重复）与有问题的词条下标。
#[derive(Default)]
struct EntryScan {
    seen: std::collections::HashSet<String>,
    bad: Vec<usize>,
}

fn check_entry(
    dictionary: &Dictionary,
    entry: &DictEntry,
    position: usize,
    vocab: &Vocab,
    limits: &DictLimits,
    issues: &mut DictionaryIssues,
    scan: &mut EntryScan,
) {
    let field = |name: &str| format!("entries[{position}].{name}");
    if entry.key.is_empty() {
        issues.error(dictionary, PackIssueCode::Schema, field("key"));
        scan.bad.push(position);
        return;
    }
    if dictionary.kind != DictionaryKind::Keywords && entry.key.len() > limits.max_key_bytes {
        // `keywords` 词典的词条长度由引擎合成规则时按关键词限额查，这里不重复报。
        issues.error(dictionary, PackIssueCode::TermTooLong, field("key"));
        scan.bad.push(position);
        return;
    }
    // 重复的词条：忽略大小写的词典按小写比较；只告警（索引里两份都留，匹配键去重）。
    let folded = if dictionary.case_insensitive {
        entry.key.to_lowercase()
    } else {
        entry.key.clone()
    };
    if !scan.seen.insert(folded) {
        issues.warn(dictionary, PackIssueCode::DuplicateRule, field("key"));
    }
    if dictionary.kind == DictionaryKind::Keywords {
        if entry.value.is_some() {
            issues.warn(dictionary, PackIssueCode::Schema, field("value"));
        }
        return;
    }
    if dictionary.kind == DictionaryKind::Exclusion {
        // 结构属性（type / mode / verdict）与标注由排除表的解析检查（`exclusion::parse_exclusion_entry`）。
        return;
    }
    match dictionary.kind {
        DictionaryKind::PublicSuffix | DictionaryKind::InternalSuffix => {
            if parse_rule(&entry.key).is_none() {
                issues.error(dictionary, PackIssueCode::Schema, field("key"));
                scan.bad.push(position);
            }
        }
        // 平台自有域名的词条必须是带点的域名形态。
        DictionaryKind::PlatformOwned
            if super::suffix::normalize_host(&entry.key).is_none_or(|host| !host.contains('.')) =>
        {
            issues.error(dictionary, PackIssueCode::Schema, field("key"));
            scan.bad.push(position);
        }
        _ => {}
    }
    let implied = implied_entity_type(dictionary.kind);
    for (at, attribute) in entry.attributes.iter().enumerate() {
        match vocab.check_attribute(implied, &attribute.name, &attribute.value) {
            Some(code @ PackIssueCode::UnknownAttribute) => {
                issues.warn(
                    dictionary,
                    code,
                    format!("entries[{position}].attributes[{at}].name"),
                );
            }
            Some(code) => {
                issues.warn(
                    dictionary,
                    code,
                    format!("entries[{position}].attributes[{at}].value"),
                );
            }
            None => {}
        }
    }
}

/// 用途对应的实体类型（词条属性按它查词表）。
pub(crate) fn implied_entity_type(kind: DictionaryKind) -> Option<EntityType> {
    match kind {
        DictionaryKind::WeakPassword => Some(EntityType::Credential),
        DictionaryKind::ProductAlias => Some(EntityType::Product),
        DictionaryKind::SensitivePath => Some(EntityType::FilePath),
        DictionaryKind::Region => Some(EntityType::Address),
        DictionaryKind::PublicSuffix
        | DictionaryKind::InternalSuffix
        | DictionaryKind::PlatformOwned => Some(EntityType::Domain),
        DictionaryKind::Threat => Some(EntityType::ThreatEntity),
        DictionaryKind::Keywords | DictionaryKind::Exclusion => None,
    }
}

/// 后缀词典的来源。
pub(crate) fn suffix_source(kind: DictionaryKind) -> Option<SuffixSource> {
    match kind {
        DictionaryKind::PublicSuffix => Some(SuffixSource::Public),
        DictionaryKind::InternalSuffix => Some(SuffixSource::Internal),
        _ => None,
    }
}

fn issue(code: PackIssueCode) -> PackIssue {
    PackIssue {
        code,
        rule: None,
        field: None,
        line: None,
    }
}

fn field_issue(code: PackIssueCode, dictionary: Option<&str>, field: &str) -> PackIssue {
    PackIssue {
        code,
        rule: dictionary.map(str::to_string),
        field: Some(field.to_string()),
        line: None,
    }
}

/// 能定位时补上行号（从 1 起）。只看偏移，不读内容。
fn with_line(mut issue: PackIssue, text: &str, span: Option<std::ops::Range<usize>>) -> PackIssue {
    issue.line =
        span.map(|span| text[..span.start.min(text.len())].matches('\n').count() as u32 + 1);
    issue
}
