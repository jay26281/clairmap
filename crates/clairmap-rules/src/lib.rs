#![forbid(unsafe_code)]
//! 规则匹配、规范化、校验器与提及 ID：纯函数库，不做 I/O、不起进程、不碰数据库与密钥（ADR-0039 D91）。
//!
//! 输入是核心从库里读出的 IR 文本（已经是 UTF-8 的块），输出是候选提及、文档标签与规范化结果。
//! 用户规则包是“半可信的配置”（D91 第 3 点）：按严格限额解析与编译，从不执行；YARA 源码在核心里只查大小，
//! 编译与匹配都在 worker 里（D92）。
//!
//! # 模块
//!
//! - [`pack`]：规则包与词典的解析、限额、签名载荷与加载时检查（正则写法、类型相容）；
//! - [`engine`]：规则集编译与逐块匹配（[`engine::Ruleset`]、[`engine::ExtractSession`]）；
//! - [`ids`]：提及 ID 与文档标签 ID（纯函数，不带密钥）；
//! - [`canon`]：规范值（纯函数）与冻结小表；
//! - [`validate`]：校验器；
//! - [`noise`]：结构性噪声过滤器；
//! - [`dict`]：词典的匹配键；
//! - [`vocab`]：属性词表（初值在 `data/vocab.toml`）；
//! - [`samples`]：样例执行（经 [`engine::Ruleset::run_samples`] 暴露）；
//! - [`builtin`]：随程序内嵌的内置规则包、词典、平台注册表与词表。
//!
//! 带值的类型（候选提及、块输入、命中）刻意不实现 `Debug`（LOG-004）。
//!
//! # 状态（切片 8）
//!
//! [`pack`]、[`engine`]、[`ids`]、[`vocab`]、[`samples`] 已实现；[`canon`] 与 [`validate`] 是骨架
//! （一律返回“未确定”/真），由 s8-a3 实现；[`noise::filters`] 是空表，由 s8-b3 实现。

/// 内置规则引擎的抽取器 ID（提及 ID 的组成部分，ADR-0039 D95 第 1 点）。
pub const ENGINE_ID: &str = "clairmap.rules";

/// 进入提及 ID 的引擎版本：只在区间语义整体变化时升（D95 第 1 点）。
/// 规则包升级不改变提及 ID。
pub const ENGINE_VERSION: u32 = 1;

/// 引擎修订：进入规则集指纹、不进入提及 ID。匹配逻辑修正后旧结果需要重抽时升它（D93 第 6 点）。
pub const ENGINE_REVISION: u32 = 1;

pub mod builtin;
pub mod canon;
pub mod dict;
pub mod engine;
pub mod ids;
pub mod noise;
pub mod pack;
pub mod samples;
pub mod validate;
pub mod vocab;

#[cfg(test)]
mod tests {
    use super::*;

    /// 依赖可用性的冒烟测试（V2 的最小版）：离线缓存里的 `idna` 1.x + `idna_adapter` 能编译并跑 UTS-46 的测试向量，
    /// 正则、字面量自动机与 base64 的 API 与本 crate 依赖的版本一致。
    // REQ: EXT-007
    #[test]
    fn ext_007_idna_and_matching_dependencies_are_usable() {
        use base64::Engine;

        assert_eq!(
            idna::domain_to_ascii("例え.jp").expect("IDN 转 ASCII"),
            "xn--r8jz45g.jp"
        );
        assert_eq!(
            idna::domain_to_ascii("EXAMPLE.com").expect("ASCII 域名"),
            "example.com"
        );
        assert!(
            regex::Regex::new(r"\b\d{1,3}(?:\.\d{1,3}){3}\b")
                .expect("正则")
                .is_match("192.0.2.1")
        );
        assert!(
            regex::Regex::new(r"(a+)+$").is_ok(),
            "线性时间正则接受嵌套量词"
        );
        assert!(regex_syntax::Parser::new().parse(r"(?P<v>\w+)").is_ok());
        let ac = aho_corasick::AhoCorasick::new(["admin", "root"]).expect("自动机");
        assert!(ac.is_match("root@example.com"));
        assert_eq!(
            base64::engine::general_purpose::STANDARD.encode(b"abc"),
            "YWJj"
        );
    }

    /// 公开接口的冒烟：常量、内置包能解析并编译、空规则的骨架模块不 panic。
    // REQ: EXT-001
    #[test]
    fn ext_001_public_api_smoke() {
        assert_eq!(ENGINE_ID, "clairmap.rules");
        assert_eq!(ENGINE_VERSION, 1);
        assert_eq!(ids::engine_extractor(), "clairmap.rules@1");

        let vocabulary: clairmap_contracts::dictionary::Vocabulary =
            toml::from_str(builtin::vocabulary()).expect("内置词表可以解析");
        let limits = pack::LoadLimits::USER;
        let parsed = pack::parse_pack(builtin::packs()[0].1, &limits).expect("内置包可以解析");
        let (ruleset, report) = engine::compile(engine::RulesetInput {
            packs: vec![(parsed, pack::PackOrigin::Builtin)],
            disabled: &std::collections::BTreeSet::new(),
            dictionaries: Vec::new(),
            registry: None,
            vocabulary: &vocabulary,
            limits_user: limits,
        });
        assert!(report.errors.is_empty());
        assert_ne!(ruleset.fingerprint(), [0u8; 32]);
        let input = canon::CanonInput {
            raw: "192.0.2.1",
            scope: canon::Scope::NotScoped,
            worker_fingerprint: None,
        };
        assert_eq!(
            canon::canonical(clairmap_contracts::ontology::EntityType::Ip, &input),
            Err(canon::CanonError::NotDeterministic)
        );
        assert!(validate::check(
            &clairmap_contracts::rulepack::Validator::Ipv4,
            "192.0.2.1"
        ));
        assert!(noise::filters().is_empty());
    }
}
