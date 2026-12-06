//! 规则包与词典的解析、限额与签名载荷（ADR-0039 D96；由 s8-a2 实现）。
//!
//! 规则包是 TOML，按契约 [`RulePack`] 严格解析（拒绝未知字段）；加载时再查规则 ID 唯一、限额、
//! `produces` 与校验器 / 嵌套类型相容、`value_group` 存在、样例齐全、属性名与取值在词表里。
//! 词表之外的属性与取值只告警、不拒绝。
//!
//! 步骤 0 的骨架：[`parse_pack`] 只做文件大小限额与按契约的 TOML 解析；
//! 加载时检查、各项限额、词表告警与编译参数由 s8-a2 实现。

use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode};
use clairmap_contracts::rulepack::RulePack;
use sha2::{Digest, Sha256};

/// 加载规则包时的限额（ADR-0039 D96 第 4 点；正则编译参数按“调研结论与开工前的裁决”改小）。内置包与用户包用不同的限额。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadLimits {
    /// 规则包文件的字节数上限。
    pub max_pack_bytes: usize,
    /// 规则数上限。
    pub max_rules: usize,
    /// 单个正则的字节数上限。
    pub max_pattern_bytes: usize,
    /// 关键词数上限（一条关键词规则的词表）。
    pub max_terms: usize,
    /// 单个关键词的字节数上限。
    pub max_term_bytes: usize,
    /// 正则编译的 `size_limit`（字节）。
    pub regex_size_limit: usize,
    /// 正则编译的 `dfa_size_limit`（字节）。
    pub dfa_size_limit: usize,
    /// 正则的嵌套深度上限（`nest_limit`）。
    pub nest_limit: u32,
    /// 单条 YARA 源码的字节数上限。
    pub max_yara_source_bytes: usize,
    /// 全部 YARA 源码的合计字节数上限。
    pub max_yara_total_bytes: usize,
}

impl LoadLimits {
    /// 内置包的限额：文件大小、规则数、正则长度与关键词数不设上限（随程序内嵌、随程序版本发布、测试强制样例全过），
    /// 正则编译参数 1 MiB / 2 MiB（后者是 `regex` 的缺省；实测典型规则 512 KiB 起全部能编），`nest_limit` 64；YARA 源码与用户包同限（契约的 [`YARA_SOURCE_MAX_BYTES`]、
    /// [`YARA_TOTAL_MAX_BYTES`]）。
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
        max_yara_source_bytes: 64 << 10,
        max_yara_total_bytes: 4 << 20,
    };

    /// 用户包的限额（ADR-0039 D96 第 4 点）：文件 ≤ 4 MiB、规则 ≤ 2,000 条、单个正则 ≤ 4 KiB、
    /// 关键词 ≤ 10 万个且单个 ≤ 256 字节、正则编译参数 1 MiB / 1 MiB（敌意的放大型模式 30 毫秒内被拒）、`nest_limit` 64、
    /// YARA 源码单条 ≤ 64 KiB 合计 ≤ 4 MiB。导入的包 ≤ 64 个（核心计数，不在这里）。
    pub const USER: Self = Self {
        max_pack_bytes: 4 << 20,
        max_rules: 2_000,
        max_pattern_bytes: 4 << 10,
        max_terms: 100_000,
        max_term_bytes: 256,
        regex_size_limit: 1 << 20,
        dfa_size_limit: 1 << 20,
        nest_limit: 64,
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

/// 编译一组规则包时的报告：出错的包整包跳过并记在 `errors` 里，不让一个坏包拖垮全部。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadReport {
    /// 错误（包被跳过）。
    pub errors: Vec<PackIssue>,
    /// 告警（包照常参与编译：词表之外的属性与取值、缺样例等）。
    pub warnings: Vec<PackIssue>,
}

impl LoadReport {
    /// 没有任何问题。
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty() && self.warnings.is_empty()
    }
}

/// 解析一个规则包：文件大小限额、按契约的 TOML 解析。
///
/// 问题用契约的 [`PackIssue`] 表示：只有代码与位置（规则 ID、字段、行号），不带自由文本。
///
/// 步骤 0 的骨架只做两件事；TODO(s8-a2)：加载时检查（规则 ID 唯一、`produces` 与校验器 / 嵌套类型相容、`value_group` 存在、
/// 样例齐全）、各项限额（规则数、正则长度、关键词数与长度、YARA 源码大小）、范围检查（`confidence`、`max_len`、`min_engine`）与词表告警。
pub fn parse_pack(text: &str, limits: &LoadLimits) -> Result<RulePack, PackIssue> {
    if text.len() > limits.max_pack_bytes {
        return Err(issue(PackIssueCode::TooLarge));
    }
    toml::from_str::<RulePack>(text).map_err(|error| {
        // TOML 的错误带位置（span）；只取行号，不带任何内容。
        let line = error
            .span()
            .map(|span| text[..span.start.min(text.len())].matches('\n').count() as u32 + 1);
        PackIssue {
            code: PackIssueCode::Syntax,
            rule: None,
            field: None,
            line,
        }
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

    #[test]
    fn ext_005_parse_pack_skeleton_parses_contract_toml_and_enforces_the_size_limit() {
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

        // 不符合契约（未知字段）：TOML 能解析，按契约反序列化失败，骨架一律报 schema。
        let Err(unknown) = parse_pack(
            "format_version = 1\nid = \"x\"\nname = \"y\"\nversion = \"1\"\nrules = []\nunknown = 1\n",
            &LoadLimits::USER,
        ) else {
            panic!("未知字段应当被拒绝");
        };
        assert_eq!(
            unknown.code,
            PackIssueCode::Syntax,
            "TODO(s8-a2)：区分 schema"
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
        assert_eq!(user.regex_size_limit, 1 << 20);
        assert_eq!(user.dfa_size_limit, 1 << 20);
        assert_eq!(user.nest_limit, 64);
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
    }
}
