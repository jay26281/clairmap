//! 规则包与词典的解析、限额与签名载荷（ADR-0039 D96）。
//!
//! 规则包是 TOML，按契约 [`RulePack`] 严格解析（拒绝未知字段）。加载分两层：
//!
//! - [`parse_pack`] 做**包级**检查：文件大小、TOML 语法、契约 Schema、包 ID 的形态、`min_engine`、规则数上限、
//!   规则 ID 唯一且只含 `[a-z0-9._-]`。任何一项不过，整个包不加载（调用方拿到一个 [`PackIssue`]）。
//! - **规则级**检查在 [`crate::engine::compile`] 里做（正则写法与编译、限额、命名捕获组、校验器与嵌套类型相容、
//!   样例齐全、词表、词典引用），有问题的**那一条规则**不加载。编译时还检查用户包的正则编译预算，超预算整包不加载。
//!   问题全部记进 [`LoadReport`]，不影响别的包。
//!
//! 词表之外的属性与取值只告警、不拒绝。问题一律用契约的 [`PackIssue`] 表示：只有代码与位置，不带自由文本，
//! 更不带样例文本与匹配到的值（LOG-004）。
//!
//! - [`regex_style`]：正则写法检查（裁决 V2）与门控字面量抽取（裁决 V4）；
//! - [`checks`]：不依赖编译的规则级检查（字段之间的配合、校验器与嵌套类型的相容）。

mod checks;
mod regex_style;

pub(crate) use checks::{
    RelationMapping, nested_compatible, nested_relation, sibling_relation, static_rule_issues,
    validator_compatible,
};
pub(crate) use regex_style::{MAX_GATE_LITERALS, MIN_LITERAL_BYTES};
pub(crate) use regex_style::{Parsed, StyleProblem, check_style, parse_pattern, required_literals};

use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode};
use clairmap_contracts::rulepack::{RULE_PACK_VERSION, RulePack};
use sha2::{Digest, Sha256};

use crate::ENGINE_VERSION;

/// 加载规则包时的限额（ADR-0039 D96 第 4 点；正则编译参数按“调研结论与开工前的裁决”改小，裁决 V3）。
/// 内置包与用户包用不同的限额。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadLimits {
    /// 规则包文件的字节数上限。
    pub max_pack_bytes: usize,
    /// 规则数上限。
    pub max_rules: usize,
    /// 单个正则的字节数上限。
    pub max_pattern_bytes: usize,
    /// 关键词数上限（一条关键词规则的词表，含引用的词典词条）。
    pub max_terms: usize,
    /// 单个关键词的字节数上限。
    pub max_term_bytes: usize,
    /// 正则编译的 `size_limit`（字节）：映射到 meta 的 `nfa_size_limit`，只管单个 NFA 构建时的记账，不是编译结果总大小。
    pub regex_size_limit: usize,
    /// 正则的 `dfa_size_limit`（字节）：匹配时惰性 DFA 的缓存上限，映射到 meta 的 `hybrid_cache_capacity`。
    /// 不是 meta 编译期完全 DFA 的同名限额，也不会导致正则编译被拒。
    pub dfa_size_limit: usize,
    /// 正则的嵌套深度上限（`nest_limit`）。
    pub nest_limit: u32,
    /// 一个包里全部正则的编译内存预算（字节）：成功的按 `memory_usage`（前后向 NFA、预筛自动机等的堆内存估计）记账；
    /// 超过单条 `size_limit` 被拒的按 `size_limit` 记账（被拒之前已经花了构建的时间）。合计超过预算时停止编译、
    /// 整包不加载（不带规则 ID 的 `pack_over_budget`，字段指向触发超额的正则）。这是逐包记账，不是进程的峰值内存上限。
    /// `usize::MAX` 表示不设预算（内置包）。
    pub max_compiled_bytes: usize,
    /// 单条 YARA 源码的字节数上限。
    pub max_yara_source_bytes: usize,
    /// 全部 YARA 源码的合计字节数上限。
    pub max_yara_total_bytes: usize,
}

impl LoadLimits {
    /// 内置包的限额：文件大小、规则数、正则长度与关键词数不设上限（随程序内嵌、随程序版本发布、测试强制样例全过），
    /// 规则正则的 `size_limit` 1 MiB、惰性 DFA 缓存 2 MiB、`nest_limit` 64，不设编译结果的预算；YARA 源码与用户包同限
    /// （契约的 [`YARA_SOURCE_MAX_BYTES`]、[`YARA_TOTAL_MAX_BYTES`]）。实测 960 条正则在 1 MiB 下全部编过，所需 NFA 限额
    /// 最高的 `clairmap.credential/cred.token-aws-session` 约需 867 KiB。内置包的示例值正则沿用 `Regex::new` 的缺省。
    ///
    /// [`YARA_SOURCE_MAX_BYTES`]: clairmap_contracts::worker::YARA_SOURCE_MAX_BYTES
    /// [`YARA_TOTAL_MAX_BYTES`]: clairmap_contracts::worker::YARA_TOTAL_MAX_BYTES
    pub const BUILTIN: Self = Self {
        max_pack_bytes: usize::MAX,
        max_rules: usize::MAX,
        max_pattern_bytes: usize::MAX,
        max_terms: usize::MAX,
        max_term_bytes: usize::MAX,
        regex_size_limit: 1 << 20,
        dfa_size_limit: 2 << 20,
        nest_limit: 64,
        max_compiled_bytes: usize::MAX,
        max_yara_source_bytes: 64 << 10,
        max_yara_total_bytes: 4 << 20,
    };

    /// 用户包的限额（ADR-0039 D96 第 4 点；正则的单条限额与预算按 V6 的实测改定，数字见 rule-pack.md 第 9.5 节）：
    /// 文件 ≤ 4 MiB、规则 ≤ 2,000 条、单个正则 ≤ 4 KiB、关键词 ≤ 10 万个且单个 ≤ 256 字节、正则的 `size_limit` 512 KiB、
    /// `dfa_size_limit` 1 MiB、`nest_limit` 64、编译结果合计 ≤ 32 MiB、YARA 源码单条 ≤ 64 KiB 合计 ≤ 4 MiB。
    /// 导入的包 ≤ 64 个（核心计数，不在这里）。
    ///
    /// 取值依据（Linux 测试机，release）：
    ///
    /// - `size_limit` 512 KiB：按这套用户限额编译内置包的 960 条正则有 34 条编不过，所需限额在 538–866 KiB 之间；其中 24 条是
    ///   config 包键值规则共用的值正则 `^(?P<value>[^ \t\r\n][^\r\n]{1,511})$`（Unicode 语义的取反类上的有界重复，要 538 KiB；
    ///   同样的范围写成 ASCII 的 `[ -~]{1,511}` 是 56 KiB）。被拒的正则也花了构建的时间，按 512 KiB 记账，
    ///   一包里第 65 条这样的正则就把预算用完。
    /// - `dfa_size_limit` 保持裁决 V3 的 1 MiB：它限制惰性 DFA 的缓存，不改变完全 DFA 的编译限额。
    /// - 预算 32 MiB：内置包中编译结果不超过 256 KiB 的 887 条正则合计约 21.6 MiB，32 MiB 约是它的 1.5 倍。V6 中
    ///   471 条、每条 390 个短字面量分支的用户包约用 31 MiB，加载 1.8–2.0 秒、峰值常驻约 53 MiB，给 5 秒与 256 MiB 的目标
    ///   留出余量；接近文件或规则数上限的几个超预算正则包都在 0.6 秒内被拒。不把单包预算当作跨包或进程峰值的上限。
    pub const USER: Self = Self {
        max_pack_bytes: 4 << 20,
        max_rules: 2_000,
        max_pattern_bytes: 4 << 10,
        max_terms: 100_000,
        max_term_bytes: 256,
        regex_size_limit: 512 << 10,
        dfa_size_limit: 1 << 20,
        nest_limit: 64,
        max_compiled_bytes: 32 << 20,
        max_yara_source_bytes: 64 << 10,
        max_yara_total_bytes: 4 << 20,
    };
}

/// 规则集的来源（编译时用：内置包不需要签名，导入的包按签名情况标“未签名”）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackOrigin {
    /// 随程序内嵌的内置包。
    Builtin,
    /// 用户导入的包；`signed` 为真表示带有效签名。
    Imported {
        /// 是否带有效签名。
        signed: bool,
    },
}

/// 编译一组规则包时的报告：包级出错的包整包跳过并记在 `errors` 里，规则级出错的规则跳过，
/// 都不让一个坏包拖垮全部。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadReport {
    /// 错误（包或规则被跳过）。
    pub errors: Vec<PackIssue>,
    /// 告警（包照常参与编译：词表之外的属性与取值、缺样例、用户包的正则写法等）。
    pub warnings: Vec<PackIssue>,
    /// 没有必需字面量、每个块都要整块扫描的正则与关键词规则（`<包 ID>/<规则 ID>`，按字典序）。
    /// 它们决定吞吐，`rule check` 要列出来（裁决 V3）。
    pub ungated_rules: Vec<String>,
}

impl LoadReport {
    /// 没有任何问题。
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty() && self.warnings.is_empty()
    }
}

/// 规则 ID 允许的字符与长度上限。
pub(crate) const RULE_ID_MAX_CHARS: usize = 64;

/// 解析一个规则包：包级检查（文件大小限额、TOML 语法、契约 Schema、包 ID 形态、`min_engine`、规则数、规则 ID）。
///
/// 问题用契约的 [`PackIssue`] 表示：只有代码与位置（规则 ID、字段、行号），不带自由文本。
/// TOML 的语法错误与 Schema 错误带行号（能定位时）。
pub fn parse_pack(text: &str, limits: &LoadLimits) -> Result<RulePack, PackIssue> {
    if text.len() > limits.max_pack_bytes {
        return Err(issue(PackIssueCode::TooLarge));
    }
    // 先按通用的表解析一遍，只为了把语法错误与 Schema 错误分开；再按契约解析，拿到出错字段的行号。
    if let Err(error) = toml::from_str::<toml::Table>(text) {
        return Err(with_line(issue(PackIssueCode::Syntax), text, error.span()));
    }
    let pack: RulePack = toml::from_str(text)
        .map_err(|error| with_line(issue(PackIssueCode::Schema), text, error.span()))?;
    if pack.format_version != RULE_PACK_VERSION {
        return Err(field_issue(PackIssueCode::Schema, None, "format_version"));
    }
    if !is_pack_id(&pack.id) {
        return Err(field_issue(PackIssueCode::Schema, None, "id"));
    }
    match pack.min_engine {
        Some(0) => return Err(field_issue(PackIssueCode::Schema, None, "min_engine")),
        Some(min_engine) if min_engine > ENGINE_VERSION => {
            return Err(field_issue(PackIssueCode::EngineTooOld, None, "min_engine"));
        }
        _ => {}
    }
    if pack.rules.len() > limits.max_rules {
        return Err(issue(PackIssueCode::TooManyRules));
    }
    let mut seen = std::collections::HashSet::new();
    for (index, rule) in pack.rules.iter().enumerate() {
        let field = format!("rules[{index}].id");
        if rule.id.is_empty()
            || rule.id.len() > RULE_ID_MAX_CHARS
            || !rule.id.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || byte == b'.'
                    || byte == b'_'
                    || byte == b'-'
            })
        {
            return Err(PackIssue {
                code: PackIssueCode::Schema,
                rule: Some(rule.id.clone()),
                field: Some(field),
                line: None,
            });
        }
        if !seen.insert(rule.id.as_str()) {
            return Err(PackIssue {
                code: PackIssueCode::DuplicateRule,
                rule: Some(rule.id.clone()),
                field: Some(field),
                line: None,
            });
        }
    }
    Ok(pack)
}

/// 包 ID 是反向域名：至少两段，每段 1–63 个字符，只含小写字母、数字与连字符，不以连字符开头或结尾。
///
/// 只认小写，`clairmap.` 前缀因此不会被大小写变体绕过（裁决 V7）。
///
/// 词典 ID 用同一条规则；核心的 `dict remove` 在写审计之前先按它校验命令行给出的 ID。
pub fn is_pack_id(id: &str) -> bool {
    if id.len() > 253 || !id.contains('.') {
        return false;
    }
    id.split('.').all(|label| {
        (1..=63).contains(&label.len())
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    })
}

fn issue(code: PackIssueCode) -> PackIssue {
    PackIssue {
        code,
        rule: None,
        field: None,
        line: None,
    }
}

fn field_issue(code: PackIssueCode, rule: Option<&str>, field: &str) -> PackIssue {
    PackIssue {
        code,
        rule: rule.map(str::to_string),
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

/// 签名载荷：去掉 `signature` 后的 JSON 形态。核心对它做 JCS（RFC 8785）后验 Ed25519 签名
/// （ADR-0039 D96 第 3 点；规则 crate 不碰密码学）。
pub fn signing_payload_json(pack: &RulePack) -> serde_json::Value {
    let mut payload = serde_json::to_value(pack).unwrap_or(serde_json::Value::Null);
    if let Some(object) = payload.as_object_mut() {
        object.remove("signature");
    }
    payload
}

/// 文本的 SHA-256（规则包、词典、注册表、词表的摘要；参与规则集指纹，D93 第 6 点）。
pub fn text_digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// 一个数据结构（规则包、词典、注册表、词表）的 SHA-256：对它按契约序列化的紧凑 JSON 求摘要，
/// 去掉最外层的 `signature`（重新签名不改变匹配结果）。所有对象递归按 UTF-8 键字节序排序，保留数组顺序及
/// `serde_json` 的数字、字符串写法；不依赖 `preserve_order`，也不是签名用的 JCS。
pub(crate) fn struct_digest<T: serde::Serialize>(value: &T) -> [u8; 32] {
    let mut json = serde_json::to_value(value).unwrap_or(serde_json::Value::Null);
    if let Some(object) = json.as_object_mut() {
        object.remove("signature");
    }
    json.sort_all_objects();
    match serde_json::to_string(&json) {
        Ok(text) => text_digest(&text),
        Err(_) => [0xff; 32],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
format_version = 1
id = "example.custom"
name = "自定义"
version = "1.0.0"
rules = []
"#;

    fn rule(id: &str) -> String {
        format!(
            "[[rules]]\nid = \"{id}\"\nname = \"n\"\ncategory = \"custom\"\nseverity = \"info\"\n[rules.matcher]\ntype = \"regex\"\npattern = \"abc\"\n"
        )
    }

    #[test]
    fn ext_005_parse_pack_parses_contract_toml_and_enforces_the_size_limit() {
        let pack = parse_pack(MINIMAL, &LoadLimits::USER).expect("解析");
        assert_eq!(pack.id, "example.custom");
        assert!(pack.rules.is_empty());
        assert!(LoadReport::default().is_empty());

        // 超过文件大小限额：too_large。
        let limits = LoadLimits {
            max_pack_bytes: 8,
            ..LoadLimits::USER
        };
        assert!(
            parse_pack(MINIMAL, &limits) == Err(issue(PackIssueCode::TooLarge)),
            "超过文件大小限额"
        );

        // TOML 语法错误：syntax，带行号，不带内容。
        let Err(broken) = parse_pack("format_version = 1\nid = \n", &LoadLimits::USER) else {
            panic!("语法错误应当被拒绝");
        };
        assert_eq!(broken.code, PackIssueCode::Syntax);
        assert_eq!(broken.line, Some(2));
        let Err(broken) = parse_pack(
            "format_version = 1\nid = \"a.b\"\nid = \"c.d\"\n",
            &LoadLimits::USER,
        ) else {
            panic!("重复的键应当被拒绝");
        };
        assert_eq!(broken.code, PackIssueCode::Syntax);

        // 不符合契约（未知字段、类型不符、缺少字段）：schema，带行号。
        let Err(unknown) = parse_pack(
            "format_version = 1\nid = \"x.y\"\nname = \"y\"\nversion = \"1\"\nrules = []\nunknown = 1\n",
            &LoadLimits::USER,
        ) else {
            panic!("未知字段应当被拒绝");
        };
        assert_eq!(unknown.code, PackIssueCode::Schema);
        assert_eq!(unknown.line, Some(6));
        let Err(typed) = parse_pack(
            "format_version = 1\nid = \"x.y\"\nname = \"y\"\nversion = \"1\"\nrules = [{ id = 1 }]\n",
            &LoadLimits::USER,
        ) else {
            panic!("类型不符应当被拒绝");
        };
        assert_eq!(typed.code, PackIssueCode::Schema);
        assert_eq!(typed.line, Some(5));
        let Err(missing) = parse_pack(
            "format_version = 1\nid = \"x.y\"\nrules = []\n",
            &LoadLimits::USER,
        ) else {
            panic!("缺少字段应当被拒绝");
        };
        assert_eq!(missing.code, PackIssueCode::Schema);
        // 正则写错了、命名捕获组不存在之类是规则级问题，留给编译去报：这里照常解析成功。
        let one_rule = format!(
            "format_version = 1\nid = \"a.b\"\nname = \"n\"\nversion = \"1\"\n{}",
            rule("r")
        );
        assert!(
            parse_pack(&one_rule, &LoadLimits::USER).is_ok(),
            "带一条规则的包可以解析"
        );
    }

    #[test]
    fn ext_005_limits_follow_adr_0039_d96() {
        let user = LoadLimits::USER;
        assert_eq!(user.max_pack_bytes, 4 << 20);
        assert_eq!(user.max_rules, 2_000);
        assert_eq!(user.max_pattern_bytes, 4 << 10);
        assert_eq!(user.max_terms, 100_000);
        assert_eq!(user.max_term_bytes, 256);
        assert_eq!(user.regex_size_limit, 512 << 10);
        assert_eq!(user.dfa_size_limit, 1 << 20);
        assert_eq!(user.nest_limit, 64);
        assert_eq!(user.max_compiled_bytes, 32 << 20);
        assert_eq!(
            user.max_yara_source_bytes,
            clairmap_contracts::worker::YARA_SOURCE_MAX_BYTES
        );
        assert_eq!(
            user.max_yara_total_bytes,
            clairmap_contracts::worker::YARA_TOTAL_MAX_BYTES
        );
        let builtin = LoadLimits::BUILTIN;
        assert_eq!(builtin.regex_size_limit, 1 << 20);
        assert_eq!(builtin.dfa_size_limit, 2 << 20);
        assert_eq!(builtin.nest_limit, 64);
        assert!(builtin.max_rules > user.max_rules);
        assert_eq!(builtin.max_compiled_bytes, usize::MAX, "内置包不设预算");
        // 内置包的单条限额不低于内置包里 NFA 记账最大的一条（实测 867 KiB，见 ADR-0039 实现回写）。
        assert!(builtin.regex_size_limit >= 868 << 10);
        assert!(builtin.regex_size_limit > user.regex_size_limit);
    }

    #[test]
    fn ext_005_signing_payload_drops_the_signature_and_digest_is_sha256() {
        let mut pack = parse_pack(MINIMAL, &LoadLimits::USER).expect("解析");
        pack.signature = Some(clairmap_contracts::common::Signature {
            algorithm: "ed25519".into(),
            key_id: "00".into(),
            value: "AA".into(),
        });
        let payload = signing_payload_json(&pack);
        assert!(payload.get("signature").is_none());
        assert_eq!(payload["id"], "example.custom");
        // 已知答案：SHA-256("abc")。
        let hex: String = text_digest("abc")
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // 结构摘要只取决于字段值，与签名无关。
        let with_signature = struct_digest(&pack);
        pack.signature = None;
        assert_eq!(struct_digest(&pack), with_signature);
        pack.name = "改名".into();
        assert_ne!(struct_digest(&pack), with_signature);
    }

    #[test]
    fn ext_005_struct_digest_sorts_nested_object_keys_but_not_arrays() {
        let first = serde_json::json!({
            "ä": 1, "z": [{"雪": 2, "a": 0.625}, {"y": "引号\"", "b": [true, null]}],
            "signature": "重新签名不影响结构摘要"
        });
        let reordered = serde_json::json!({
            "z": [{"a": 0.625, "雪": 2}, {"b": [true, null], "y": "引号\""}], "ä": 1
        });
        let hex = |value: &serde_json::Value| {
            struct_digest(value)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        };
        assert_eq!(
            hex(&first),
            "37d1a2b47ccef689597ccae37b3dca838541ef0e52adf9d26572c6933859b866"
        );
        assert_eq!(struct_digest(&reordered), struct_digest(&first));

        let mut swapped = reordered;
        swapped["z"].as_array_mut().expect("数组").swap(0, 1);
        assert_ne!(struct_digest(&swapped), struct_digest(&first));
    }

    #[test]
    fn ext_005_reserved_namespace_and_engine_version_at_load() {
        let head = "format_version = 1\nname = \"n\"\nversion = \"1.0.0\"\nrules = []\n";
        // 包 ID 必须是反向域名形态。
        for bad in [
            "single",
            "Example.Custom",
            "clairmap..network",
            "-a.b",
            "a.b-",
            "a.b c",
        ] {
            assert!(
                parse_pack(&format!("id = \"{bad}\"\n{head}"), &LoadLimits::USER).is_err(),
                "{bad} 不是合法的包 ID"
            );
            assert!(!is_pack_id(bad), "{bad}");
        }
        for good in [
            "example.custom",
            "clairmap.network",
            "a.b",
            "a-1.b2",
            "x.y.z",
        ] {
            assert!(is_pack_id(good), "{good}");
            assert!(
                parse_pack(&format!("id = \"{good}\"\n{head}"), &LoadLimits::USER).is_ok(),
                "{good}"
            );
        }
        // min_engine 高于当前引擎版本：engine_too_old；等于或低于都可以；0 是越界。
        let Err(old) = parse_pack(
            &format!("id = \"a.b\"\nmin_engine = {}\n{head}", ENGINE_VERSION + 1),
            &LoadLimits::USER,
        ) else {
            panic!("min_engine 过高应当被拒绝");
        };
        assert_eq!(old.code, PackIssueCode::EngineTooOld);
        assert_eq!(old.field.as_deref(), Some("min_engine"));
        assert!(
            parse_pack(
                &format!("id = \"a.b\"\nmin_engine = {ENGINE_VERSION}\n{head}"),
                &LoadLimits::USER
            )
            .is_ok()
        );
        let Err(zero) = parse_pack(
            &format!("id = \"a.b\"\nmin_engine = 0\n{head}"),
            &LoadLimits::USER,
        ) else {
            panic!("min_engine = 0 是越界");
        };
        assert_eq!(zero.code, PackIssueCode::Schema);
        // 格式版本不是 1。
        let Err(version) = parse_pack(
            "format_version = 2\nid = \"a.b\"\nname = \"n\"\nversion = \"1\"\nrules = []\n",
            &LoadLimits::USER,
        ) else {
            panic!("不认识的格式版本");
        };
        assert_eq!(version.code, PackIssueCode::Schema);
    }

    #[test]
    fn ext_004_pack_level_rule_limits_and_rule_ids() {
        let head = "format_version = 1\nid = \"a.b\"\nname = \"n\"\nversion = \"1.0.0\"\n";
        // 规则数上限。
        let two = format!("{head}{}{}", rule("r1"), rule("r2"));
        let limits = LoadLimits {
            max_rules: 1,
            ..LoadLimits::USER
        };
        assert!(
            parse_pack(&two, &limits) == Err(issue(PackIssueCode::TooManyRules)),
            "规则数超过上限"
        );
        assert!(parse_pack(&two, &LoadLimits::USER).is_ok());
        // 规则 ID 重复、字符越界。
        let dup = format!("{head}{}{}", rule("same"), rule("same"));
        let Err(duplicate) = parse_pack(&dup, &LoadLimits::USER) else {
            panic!("规则 ID 重复");
        };
        assert_eq!(duplicate.code, PackIssueCode::DuplicateRule);
        assert_eq!(duplicate.rule.as_deref(), Some("same"));
        assert_eq!(duplicate.field.as_deref(), Some("rules[1].id"));
        for bad in ["Upper", "with space", "中文", "a/b", "", &"x".repeat(65)] {
            let pack_text = format!("{head}{}", rule(bad));
            let Err(bad_rule) = parse_pack(&pack_text, &LoadLimits::USER) else {
                panic!("规则 ID {bad:?} 应当被拒绝");
            };
            assert_eq!(bad_rule.code, PackIssueCode::Schema);
            assert_eq!(bad_rule.field.as_deref(), Some("rules[0].id"));
        }
        assert!(parse_pack(&format!("{head}{}", rule("a-b_c.0")), &LoadLimits::USER).is_ok());
    }
}
