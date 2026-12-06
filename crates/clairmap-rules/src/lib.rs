#![forbid(unsafe_code)]
//! 规则匹配、规范化、校验器与提及 ID：纯函数库，不做 I/O、不起进程、不碰数据库与密钥（ADR-0039 D91）。
//!
//! 输入是核心从库里读出的 IR 文本（已经是 UTF-8 的块），输出是候选提及、文档标签与规范化结果。
//! 用户规则包是“半可信的配置”（D91 第 3 点）：按严格限额解析与编译，从不执行；YARA 源码在核心里只查大小，
//! 编译与匹配都在 worker 里（D92）。
//!
//! # 模块
//!
//! - [`pack`]：规则包与词典的解析、限额与签名载荷；
//! - [`engine`]：规则集编译与逐块匹配（[`engine::Ruleset`]、[`engine::ExtractSession`]）；
//! - [`ids`]：提及 ID 与文档标签 ID（纯函数，不带密钥）；
//! - [`canon`]：规范值（纯函数）与冻结小表；
//! - [`validate`]：校验器；
//! - [`noise`]：结构性噪声过滤器；
//! - [`dict`]：词典的匹配键；
//! - [`vocab`]：属性词表；
//! - [`samples`]：样例执行（经 [`engine::Ruleset::run_samples`] 暴露）；
//! - [`builtin`]：随程序内嵌的内置规则包、词典、平台注册表与词表。
//!
//! 带值的类型（候选提及、块输入、命中）刻意不实现 `Debug`（LOG-004）。
//!
//! # 步骤 0 的状态
//!
//! 切片 8 的接口冻结（s8-step0）：除 [`builtin`] 外各模块都是骨架——返回空结果或“未确定”错误，
//! 没有任何匹配与规范化逻辑；每个骨架标着由哪条轨道实现。

/// 内置规则引擎的抽取器 ID（提及 ID 的组成部分，ADR-0039 D95 第 1 点）。
pub const ENGINE_ID: &str = "clairmap.rules";

/// 进入提及 ID 的引擎版本：只在区间语义整体变化时升（D95 第 1 点）。
/// 规则包升级不改变提及 ID。
pub const ENGINE_VERSION: u32 = 1;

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

    /// 步骤 0 的骨架自检：公开接口都能调用，返回空结果，不 panic、不 `todo!`。
    #[test]
    fn ext_001_skeleton_api_returns_empty_results() {
        assert_eq!(ENGINE_ID, "clairmap.rules");
        assert_eq!(ENGINE_VERSION, 1);

        let vocabulary = crate::vocab::Vocab::from_contract(&builtin_vocabulary());
        assert_eq!(
            vocabulary.check_attribute(None, "scope", "special"),
            None,
            "骨架一律不报词表问题"
        );

        let limits = pack::LoadLimits::USER;
        let parsed = pack::parse_pack(builtin::packs()[0].1, &limits).expect("内置包可以解析");
        assert!(parsed.rules.is_empty());
        assert_eq!(
            pack::text_digest(""),
            <[u8; 32]>::from(sha2::Sha256::digest(b"")),
            "空文本的 SHA-256"
        );
        let payload = pack::signing_payload_json(&parsed);
        assert!(payload.get("signature").is_none());
        assert_eq!(payload["id"], parsed.id);

        let (ruleset, report) = engine::compile(engine::RulesetInput {
            packs: vec![(parsed, pack::PackOrigin::Builtin)],
            disabled: &std::collections::BTreeSet::new(),
            dictionaries: Vec::new(),
            registry: None,
            vocabulary: &builtin_vocabulary(),
            limits_user: limits,
        });
        assert!(report.errors.is_empty() && report.warnings.is_empty());
        assert_eq!(ruleset.fingerprint(), [0u8; 32]);
        assert!(ruleset.yara_rules().is_empty());
        assert_eq!(ruleset.yara_digest(), None);
        assert!(ruleset.run_samples("clairmap.network").failed.is_empty());
        assert!(
            ruleset
                .test_text("clairmap.network", "192.0.2.1")
                .is_empty()
        );

        let mut session = ruleset.begin(
            engine::DocInput {
                document_id: "doc_1".into(),
            },
            engine::Budget {
                deadline: None,
                max_mentions: 10,
            },
        );
        let locator = clairmap_contracts::ir::Locator::default();
        session
            .feed(&engine::BlockInput {
                seq: 0,
                block_id: "blk_1",
                parent_seq: None,
                kind: &clairmap_contracts::ir::BlockKind::Paragraph,
                text: "192.0.2.1",
                locator: &locator,
                hidden: None,
                origin: clairmap_contracts::ir::TextOrigin::Native,
                confidence: None,
            })
            .expect("喂块");
        session
            .feed_external_ref(&engine::ExternalRefInput {
                kind: clairmap_contracts::ir::ExternalRefKind::Hyperlink,
                target: "http://example.invalid/",
                block_seq: Some(0),
            })
            .expect("喂外部引用");
        let extraction = session.finish().expect("结束");
        assert!(extraction.mentions.is_empty() && extraction.tags.is_empty());
        assert!(!extraction.truncated);
        assert_eq!(extraction.stats.blocks, 0);

        assert!(ids::mention_id_with("x", "1", "blk", span(), &[], entity()).is_empty());
        assert!(ids::mention_id("blk", span(), &[], entity()).is_empty());
        assert!(ids::doc_tag_id("doc", "rule", "r", "t").is_empty());

        let input = canon::CanonInput {
            raw: "192.0.2.1",
            scope: canon::Scope::NotScoped,
            worker_fingerprint: None,
        };
        assert_eq!(
            canon::canonical(entity(), &input),
            Err(canon::CanonError::NotDeterministic)
        );
        assert_eq!(
            canon::host_key("example.com"),
            Err(canon::CanonError::NotDeterministic)
        );
        assert_eq!(
            canon::site_key("http://example.com/"),
            Err(canon::CanonError::NotDeterministic)
        );
        assert_eq!(
            canon::normalize_path("/a/b"),
            Err(canon::CanonError::NotDeterministic)
        );
        assert!(!canon::is_frozen(entity()));

        assert!(validate::check(
            &clairmap_contracts::rulepack::Validator::Ipv4,
            "192.0.2.1"
        ));
        assert!(noise::filters().is_empty());
        assert!(dict::match_keys(entity(), "192.0.2.1", &dict::Dictionaries::default()).is_empty());
    }

    use sha2::Digest;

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

    fn span() -> clairmap_contracts::common::Span {
        clairmap_contracts::common::Span { start: 0, end: 1 }
    }

    fn entity() -> clairmap_contracts::ontology::EntityType {
        clairmap_contracts::ontology::EntityType::Ip
    }

    fn builtin_vocabulary() -> clairmap_contracts::dictionary::Vocabulary {
        toml::from_str(builtin::vocabulary()).expect("内置词表可以解析")
    }
}
