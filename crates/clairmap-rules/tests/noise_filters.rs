//! 降噪过滤器的行为（EXT-008、EXT-012）：每个过滤器一正一反，示例值与占位符保留、不丢弃，排除表与公共 DNS 地址。
//!
//! 能从内置包走到引擎的类型（域名、地址、凭据）用内置规则集跑整条路径；内置包里还没有规则的类型（应用标识、
//! 端口服务、web_path）直接调公开的过滤器接口。失败信息不带样例文本（SEC-006、LOG-004）。

mod common;

use std::collections::BTreeSet;
use std::sync::OnceLock;

use clairmap_contracts::dictionary::PlatformRegistry;
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;
use clairmap_rules::builtin;
use clairmap_rules::engine::{
    Budget, CandidateMention, DocInput, Extraction, Ruleset, RulesetInput, compile,
};
use clairmap_rules::noise::{NoiseContext, NoiseVerdict, filters};
use clairmap_rules::pack::{LoadLimits, PackOrigin, parse_pack};

use common::*;

/// 全部内置包、内置词典与平台注册表（与核心的加载路径一致），整个测试二进制只编译一次。
fn builtin_ruleset() -> &'static Ruleset {
    static RULESET: OnceLock<Ruleset> = OnceLock::new();
    RULESET.get_or_init(|| {
        let vocabulary = toml::from_str(builtin::vocabulary()).expect("内置词表能按契约解析");
        let registry: PlatformRegistry =
            toml::from_str(builtin::registry()).expect("平台注册表能按契约解析");
        let packs = builtin::packs()
            .iter()
            .map(|(file, text)| {
                let pack = parse_pack(text, &LoadLimits::BUILTIN)
                    .unwrap_or_else(|issue| panic!("{file} 不能按契约解析：{issue:?}"));
                (pack, PackOrigin::Builtin)
            })
            .collect();
        let dictionaries = builtin::dictionaries()
            .iter()
            .map(|(file, text)| {
                toml::from_str(text)
                    .unwrap_or_else(|error| panic!("{file} 不能按契约解析：{error}"))
            })
            .collect();
        let (ruleset, report) = compile(RulesetInput {
            packs,
            disabled: &BTreeSet::new(),
            dictionaries,
            registry: Some(registry),
            vocabulary: &vocabulary,
            limits_user: LoadLimits::USER,
        });
        assert!(
            report.errors.is_empty() && report.warnings.is_empty(),
            "内置包加载有问题：{:?}",
            report.errors
        );
        ruleset
    })
}

/// 按过滤器顺序裁决一个候选（第一个不是保留的裁决）。
fn judge(
    ruleset: &Ruleset,
    entity_type: EntityType,
    value: &str,
    line: &str,
    block_kind: &BlockKind,
) -> NoiseVerdict {
    let context = NoiseContext {
        occurrence: None,
        entity_type,
        value,
        line,
        block_kind,
        exclusions: ruleset.dictionaries().exclusions(),
    };
    filters()
        .iter()
        .map(|filter| filter.judge(&context))
        .find(|verdict| *verdict != NoiseVerdict::Keep)
        .unwrap_or(NoiseVerdict::Keep)
}

fn judge_paragraph(
    ruleset: &Ruleset,
    entity_type: EntityType,
    value: &str,
    line: &str,
) -> NoiseVerdict {
    judge(ruleset, entity_type, value, line, &BlockKind::Paragraph)
}

fn mentions_of<'a>(
    extraction: &'a Extraction,
    entity_type: EntityType,
    raw: &str,
) -> Vec<&'a CandidateMention> {
    extraction
        .mentions
        .iter()
        .filter(|mention| mention.entity_type == entity_type && mention.raw == raw)
        .collect()
}

const COMMIT: &str = "3f2a9c1d8e4b6a7f8c9d0e1f2a3b4c5d3f2a9c1d";
const SHA1_OF_PASSWORD: &str = "5baa61e4c9b93f3f0682250b6cf8331b7ee68fd8";

/// AWS 官方示例密钥：命中、带 `example` 标记、置信度封顶 0.3，不被当成噪声压掉。
#[test]
fn ext_008_aws_example_key_hit_with_example_tag_and_low_confidence() {
    let ruleset = builtin_ruleset();
    let extraction = lines(
        ruleset,
        &[
            "aws_access_key_id = AKIAIOSFODNN7EXAMPLE",
            "aws_secret_access_key = wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        ],
    );
    let access_key = mentions_of(&extraction, EntityType::AccessKey, "AKIAIOSFODNN7EXAMPLE");
    let secret = mentions_of(
        &extraction,
        EntityType::Credential,
        "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
    );
    assert_eq!(access_key.len(), 1, "示例 AccessKey 应命中一次");
    assert_eq!(secret.len(), 1, "示例 SecretAccessKey 应命中一次");
    for mention in access_key.iter().chain(secret.iter()) {
        assert!(mention.example, "官方示例值带 example 标记");
        assert_eq!(attr(&mention.attributes, "example"), Some("true"));
        assert!(mention.confidence <= 0.3, "示例值的置信度封顶 0.3");
    }
}

/// 占位符：打示例标记、封顶置信度，但提及保留。
#[test]
fn ext_008_placeholder_marked_example_not_dropped() {
    let ruleset = builtin_ruleset();
    let extraction = run(
        ruleset,
        &[
            InputBlock::paragraph(common::leak("blk_0"), "password = <password>"),
            InputBlock::key_value(
                common::leak("blk_1"),
                "spring.datasource.password",
                "${DB_PASSWORD}",
            ),
            InputBlock::key_value(common::leak("blk_2"), "api_key", "your_api_key_here"),
        ],
    );
    let marked = extraction
        .mentions
        .iter()
        .filter(|mention| mention.example)
        .map(|mention| mention.raw.as_str())
        .collect::<Vec<_>>();
    assert!(marked.contains(&"<password>"), "模板占位符应保留");
    assert!(marked.contains(&"${DB_PASSWORD}"), "环境变量占位符应保留");
    assert!(
        marked.contains(&"your_api_key_here"),
        "说明性的占位值应保留"
    );
    for mention in extraction.mentions.iter().filter(|mention| mention.example) {
        assert!(mention.confidence <= 0.3);
    }
}

#[test]
fn ext_008_java_package_suppresses() {
    let ruleset = builtin_ruleset();
    let extraction = lines(
        ruleset,
        &[
            "import cn.pengyu.pay.gateway.service.SettleService;",
            "LOGGER.info(\"settled\")",
        ],
    );
    assert!(
        extraction.mentions.is_empty(),
        "import 语句里的包名与 logger 调用不应当成域名"
    );
    assert_eq!(extraction.stats.suppressed, 2, "压掉计入统计");
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::AppId,
            "cn.pengyu.pay.gateway",
            "package cn.pengyu.pay.gateway;"
        ),
        NoiseVerdict::Suppress,
        "段落里的 package 语句"
    );
}

#[test]
fn ext_008_java_package_keeps_true_value() {
    let ruleset = builtin_ruleset();
    // AndroidManifest 的包名：按块种类与键名看，是应用的包名，不是 Java 包语句
    assert_eq!(
        judge(
            ruleset,
            EntityType::AppId,
            "cn.pengyu.pay.gateway",
            "package=\"cn.pengyu.pay.gateway\"",
            &BlockKind::Metadata {
                name: "android.package".to_string()
            }
        ),
        NoiseVerdict::Keep
    );
    assert_eq!(
        judge(
            ruleset,
            EntityType::AppId,
            "cn.pengyu.pay.gateway",
            "package=cn.pengyu.pay.gateway",
            &BlockKind::KeyValue {
                key: "manifest.@package".to_string()
            }
        ),
        NoiseVerdict::Keep
    );
    // 文档里引用的清单片段：被引用的仍是应用的包名
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::AppId,
            "cn.pengyu.pay.gateway",
            "<manifest package=\"cn.pengyu.pay.gateway\">"
        ),
        NoiseVerdict::Keep
    );
    let extraction = lines(ruleset, &["网关地址 pay-gw.pengyu.example，端口 8443"]);
    assert_eq!(
        mentions_of(&extraction, EntityType::Domain, "pay-gw.pengyu.example").len(),
        1,
        "真正的主机不压"
    );
}

#[test]
fn ext_008_version_like_ip_suppresses() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Ip,
            "1.2.3.4",
            "Release 1.2.3.4 published"
        ),
        NoiseVerdict::Suppress
    );
    let extraction = run(
        ruleset,
        &[InputBlock::key_value(
            common::leak("blk_0"),
            "project.version",
            "1.2.3.4",
        )],
    );
    assert!(
        mentions_of(&extraction, EntityType::Ip, "1.2.3.4").is_empty(),
        "版本号键下的四段数字不是地址"
    );
    assert!(extraction.stats.suppressed >= 1);
}

#[test]
fn ext_008_version_like_ip_keeps_true_value() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Ip,
            "10.12.5.31",
            "网关 10.12.5.31:8443"
        ),
        NoiseVerdict::Keep
    );
    let extraction = lines(
        ruleset,
        &[
            "网关 10.12.5.31:8443",
            "private static final String NODE = \"192.0.2.42\";",
            "升级之后上线的服务 198.51.100.24:8443",
        ],
    );
    for address in ["10.12.5.31", "192.0.2.42", "198.51.100.24"] {
        assert_eq!(mentions_of(&extraction, EntityType::Ip, address).len(), 1);
    }
}

#[test]
fn ext_008_filename_like_domain_suppresses() {
    let ruleset = builtin_ruleset();
    let extraction = lines(
        ruleset,
        &["已解析 config.json 与 run.sh，归档 ci_build_20240520.log"],
    );
    assert!(
        extraction
            .mentions
            .iter()
            .all(|mention| mention.entity_type != EntityType::Domain),
        "文件名不应当成域名"
    );
    assert!(extraction.stats.suppressed >= 3);
}

#[test]
fn ext_008_filename_like_domain_keeps_true_value() {
    let ruleset = builtin_ruleset();
    let extraction = lines(
        ruleset,
        &["GATEWAY = \"pay-gw.pengyu.example\"; 下载 https://node.sh/install.sh"],
    );
    assert_eq!(
        mentions_of(&extraction, EntityType::Domain, "pay-gw.pengyu.example").len(),
        1
    );
    assert_eq!(
        mentions_of(&extraction, EntityType::Domain, "node.sh").len(),
        1,
        "网址里的主机不压"
    );
}

#[test]
fn ext_008_compiled_artifact_names_are_not_domains() {
    let extraction = lines(
        builtin_ruleset(),
        &[
            "classes.dex",
            "resources.arsc",
            "libexample.so",
            "AndroidManifest.xml",
            "下载 https://example.so/releases",
        ],
    );
    for name in [
        "classes.dex",
        "resources.arsc",
        "libexample.so",
        "AndroidManifest.xml",
    ] {
        assert!(mentions_of(&extraction, EntityType::Domain, name).is_empty());
    }
    assert_eq!(
        mentions_of(&extraction, EntityType::Domain, "example.so").len(),
        1
    );
}

#[test]
fn ers_010_web_path_site_is_independent_of_its_filename() {
    let ruleset = builtin_ruleset();
    for path in ["/admin/login.php", "/druid/index.html", "/wp-login.php"] {
        for document_id in ["doc_a", "doc_b"] {
            let mut session = ruleset.begin(
                DocInput {
                    document_id: document_id.into(),
                },
                Budget {
                    deadline: None,
                    max_mentions: 100,
                },
            );
            let text = format!("config.json {path}");
            session
                .feed(&InputBlock::paragraph("blk_path", &text).block_input(0))
                .expect("喂块");
            let unknown = session.finish().expect("结束");
            assert_eq!(
                mentions_of(&unknown, EntityType::WebPath, path)
                    .first()
                    .and_then(|mention| mention.normalized.as_deref()),
                Some(format!("?doc:{document_id}#{path}").as_str())
            );
        }
        for site in ["one.example.test", "two.example.test:8443"] {
            for separator in [" ", ""] {
                let known = lines(ruleset, &[&format!("https://{site}{separator}{path}")]);
                assert_eq!(
                    mentions_of(&known, EntityType::WebPath, path)
                        .first()
                        .and_then(|mention| mention.normalized.as_deref()),
                    Some(format!("{site}#{path}").as_str())
                );
            }
        }
    }
}

#[test]
fn ext_008_signer_fingerprint_is_not_a_password_hash() {
    const FINGERPRINT: &str = "25f42ffd7e01ddfba1d4e704bf4c7d48e26d28f256fddf3b94ebce66e5dd3af4";
    const PASSWORD_HASH: &str = "234dd9f3d90742cf95e63c760f623431839c62b1e7e2323c96742b9e8975ec38";
    let extraction = run(
        builtin_ruleset(),
        &[
            InputBlock::paragraph("blk_apk", "APK signature"),
            InputBlock::metadata(
                "blk_sig",
                "android.signature.v2.signer.certificate.sha256_fingerprint",
                FINGERPRINT,
                0,
            ),
            InputBlock::paragraph(
                "blk_report",
                &format!("证书 SHA-256 指纹：{FINGERPRINT}；口令哈希 {PASSWORD_HASH}"),
            ),
            InputBlock::paragraph(
                "blk_signature",
                &format!("Signature SHA-256 fingerprint: {FINGERPRINT}"),
            ),
        ],
    );
    assert_eq!(
        mentions_of(&extraction, EntityType::Certificate, FINGERPRINT).len(),
        2
    );
    assert!(mentions_of(&extraction, EntityType::PasswordHash, FINGERPRINT).is_empty());
    assert_eq!(
        mentions_of(&extraction, EntityType::PasswordHash, PASSWORD_HASH).len(),
        1
    );
}

#[test]
fn ext_008_time_like_port_suppresses() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Service,
            "12:30",
            "Release 1.2.3.4 published at 12:30 UTC"
        ),
        NoiseVerdict::Suppress
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Service,
            "23:59:59",
            "每日 23:59:59 对账"
        ),
        NoiseVerdict::Suppress
    );
}

#[test]
fn ext_008_time_like_port_keeps_true_value() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(ruleset, EntityType::Service, "8443", "网关 10.12.5.31:8443"),
        NoiseVerdict::Keep
    );
    assert_eq!(
        judge_paragraph(ruleset, EntityType::Service, "8080", "服务端口 8080/tcp"),
        NoiseVerdict::Keep
    );
}

#[test]
fn ext_008_hash_like_commit_suppresses() {
    let ruleset = builtin_ruleset();
    let line = format!("git commit {COMMIT} 已合入 main");
    assert_eq!(
        judge_paragraph(ruleset, EntityType::PasswordHash, COMMIT, &line),
        NoiseVerdict::Suppress
    );
    let extraction = lines(ruleset, &[&line, &format!("HEAD is now at {COMMIT}")]);
    assert!(
        extraction
            .mentions
            .iter()
            .all(|mention| mention.raw != COMMIT),
        "git 提交号不应当成口令哈希或密钥"
    );
}

#[test]
fn ext_008_hash_like_commit_keeps_true_value() {
    let ruleset = builtin_ruleset();
    let line = format!("口令哈希 sha1 {SHA1_OF_PASSWORD} 已泄露");
    assert_eq!(
        judge_paragraph(ruleset, EntityType::PasswordHash, SHA1_OF_PASSWORD, &line),
        NoiseVerdict::Keep
    );
    let extraction = lines(ruleset, &[&line]);
    assert_eq!(
        mentions_of(&extraction, EntityType::PasswordHash, SHA1_OF_PASSWORD).len(),
        1
    );
}

#[test]
fn ext_008_hash_like_identifier_suppresses() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::PasswordHash,
            COMMIT,
            &format!("password policy updated for admin; session={COMMIT}")
        ),
        NoiseVerdict::Suppress,
        "标识符的标签紧挨在值之前"
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Credential,
            "bDO0tdDFPu2OOjUz597TYG1TRtznn2",
            "aliyun 请求 requestId=bDO0tdDFPu2OOjUz597TYG1TRtznn2"
        ),
        NoiseVerdict::Suppress
    );
}

#[test]
fn ext_008_hash_like_identifier_keeps_true_value() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Credential,
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "AWS SecretAccessKey wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY 已轮换"
        ),
        NoiseVerdict::Keep
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::PasswordHash,
            "08874A593C088C0A401F4410B2AAE074",
            "口令哈希 08874A593C088C0A401F4410B2AAE074 已泄露"
        ),
        NoiseVerdict::Keep
    );
}

#[test]
fn ext_008_fs_path_like_web_path_suppresses() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::WebPath,
            "/etc/passwd",
            "检查 /etc/passwd 的权限"
        ),
        NoiseVerdict::Suppress
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::WebPath,
            "/usr/lib/systemd/system",
            "单元文件在 /usr/lib/systemd/system 下"
        ),
        NoiseVerdict::Suppress
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::WebPath,
            "/2024/05/20",
            "归档日期 2024/05/20"
        ),
        NoiseVerdict::Suppress
    );
}

#[test]
fn ext_008_fs_path_like_web_path_keeps_true_value() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::WebPath,
            "/api/v1/users",
            "接口 https://pay-gw.pengyu.example/api/v1/users"
        ),
        NoiseVerdict::Keep
    );
    // 扫描报告的路径列：单元格里是真实的 web_path
    assert_eq!(
        judge(
            ruleset,
            EntityType::WebPath,
            "/etc/passwd",
            "/etc/passwd",
            &BlockKind::TableCell {
                row: 1,
                column: 2,
                row_span: 1,
                col_span: 1
            }
        ),
        NoiseVerdict::Keep
    );
}

#[test]
fn ext_008_placeholder_suppresses() {
    let ruleset = builtin_ruleset();
    // 占位符的“压掉”是打示例标记而不是丢弃
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Credential,
            "${DB_PASSWORD}",
            "password = ${DB_PASSWORD}"
        ),
        NoiseVerdict::Example
    );
    assert_eq!(
        judge_paragraph(ruleset, EntityType::Credential, "xxxxxx", "api_key: xxxxxx"),
        NoiseVerdict::Example
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::ConnectionString,
            "jdbc:mysql://user:password@db.example:3306/app",
            "jdbc:mysql://user:password@db.example:3306/app"
        ),
        NoiseVerdict::Example
    );
}

#[test]
fn ext_008_placeholder_keeps_true_value() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Credential,
            "Lc#Core2026",
            "password = Lc#Core2026"
        ),
        NoiseVerdict::Keep
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Credential,
            "Admin@123",
            "password = Admin@123"
        ),
        NoiseVerdict::Keep,
        "弱口令是真实的发现"
    );
}

#[test]
fn ext_008_exclusion_table_suppresses() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::AppId,
            "com.android.settings",
            "包名 com.android.settings"
        ),
        NoiseVerdict::Suppress
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::AppId,
            "com.google.android.gms",
            "包名 com.google.android.gms"
        ),
        NoiseVerdict::Suppress
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::AppId,
            "androidx.appcompat.app.AppCompatActivity",
            "类 androidx.appcompat.app.AppCompatActivity"
        ),
        NoiseVerdict::Suppress
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Credential,
            "changeme",
            "password = changeme"
        ),
        NoiseVerdict::Example
    );
}

#[test]
fn ext_008_exclusion_table_keeps_true_value() {
    let ruleset = builtin_ruleset();
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::AppId,
            "cn.pengyu.pay",
            "包名 cn.pengyu.pay"
        ),
        NoiseVerdict::Keep
    );
    assert_eq!(
        judge_paragraph(
            ruleset,
            EntityType::Ip,
            "10.12.5.31",
            "网关 10.12.5.31:8443"
        ),
        NoiseVerdict::Keep
    );
    let extraction = lines(ruleset, &["网关 10.12.5.31:8443"]);
    assert_eq!(
        mentions_of(&extraction, EntityType::Ip, "10.12.5.31").len(),
        1
    );
}

/// 公共 DNS 服务的地址：正例取自排除表本身（表里的每个地址都标 `scope = special`），反例用文档保留段与私网地址。
#[test]
fn ext_008_exclusion_table_public_dns_annotated_special() {
    let ruleset = builtin_ruleset();
    let table: Vec<String> = ruleset
        .dictionaries()
        .exclusions()
        .iter()
        .filter(|entry| entry.entity_type == Some(EntityType::Ip))
        .map(|entry| entry.key.clone())
        .collect();
    assert!(table.len() >= 40, "公共 DNS 表的条目数");
    for address in &table {
        assert_eq!(
            clairmap_rules::canon::canonical(
                EntityType::Ip,
                &clairmap_rules::canon::CanonInput {
                    raw: address,
                    scope: clairmap_rules::canon::Scope::NotScoped,
                    worker_fingerprint: None
                }
            )
            .expect("表里的地址是合法地址"),
            *address,
            "表里的地址要写成规范形式"
        );
        assert_eq!(
            judge_paragraph(ruleset, EntityType::Ip, address, "nameserver"),
            NoiseVerdict::Annotate {
                name: "scope",
                value: "special"
            }
        );
    }
    for negative in [
        "192.0.2.1",
        "198.51.100.5",
        "203.0.113.9",
        "2001:db8::1",
        "10.12.5.31",
    ] {
        assert_eq!(
            judge_paragraph(ruleset, EntityType::Ip, negative, "nameserver"),
            NoiseVerdict::Keep,
            "文档保留段与私网地址不在公共 DNS 表里"
        );
    }
    // 整条路径：规则给的 scope = public 被排除表的 scope = special 覆盖，提及保留
    let gateways = ["192.0.2.53", "10.12.5.31"];
    let text = table
        .iter()
        .map(|address| format!("nameserver [{address}]\n"))
        .chain(
            gateways
                .iter()
                .map(|address| format!("gateway {address}\n")),
        )
        .collect::<String>();
    let extraction = lines(ruleset, &[&text]);
    for address in &table {
        let mentions = mentions_of(&extraction, EntityType::Ip, address);
        assert_eq!(mentions.len(), 1, "公共 DNS 表里的地址应保留");
        assert_eq!(attr(&mentions[0].attributes, "scope"), Some("special"));
    }
    for (address, scope) in gateways.into_iter().zip(["doc_example", "private"]) {
        let mentions = mentions_of(&extraction, EntityType::Ip, address);
        assert_eq!(mentions.len(), 1);
        assert_eq!(attr(&mentions[0].attributes, "scope"), Some(scope));
    }
}

/// 平台自有域名在噪声样本里也能标上 `scope = platform_owned`（s8-b2 的注册表与词典，这里只验证接通）。
#[test]
fn ext_008_platform_owned_domains_annotated_on_noise_samples() {
    let ruleset = builtin_ruleset();
    let extraction = lines(
        ruleset,
        &["镜像来自 registry.npmjs.org 与 github.com，构建日志里还有 jsdelivr.net"],
    );
    for host in ["registry.npmjs.org", "github.com", "jsdelivr.net"] {
        let found = mentions_of(&extraction, EntityType::Domain, host);
        assert_eq!(found.len(), 1, "平台自有域名 {host} 应命中");
        assert_eq!(
            attr(&found[0].attributes, "scope"),
            Some("platform_owned"),
            "{host}"
        );
    }
}

/// 同一个形态的两种读法：`1.2.3.4` 在版本语境里不是地址、`12:30` 在时间语境里不是端口；
/// 地址后跟真实端口时两者都保留。
#[test]
fn ext_012_conflicts_version_vs_ip_and_time_vs_port() {
    let ruleset = builtin_ruleset();
    let release = "Release 1.2.3.4 published at 12:30 UTC";
    assert_eq!(
        judge_paragraph(ruleset, EntityType::Ip, "1.2.3.4", release),
        NoiseVerdict::Suppress
    );
    assert_eq!(
        judge_paragraph(ruleset, EntityType::Service, "12:30", release),
        NoiseVerdict::Suppress
    );
    let gateway = "网关 10.12.5.31:8443 的维护窗口是 02:00–03:00";
    assert_eq!(
        judge_paragraph(ruleset, EntityType::Ip, "10.12.5.31", gateway),
        NoiseVerdict::Keep
    );
    assert_eq!(
        judge_paragraph(ruleset, EntityType::Service, "8443", gateway),
        NoiseVerdict::Keep
    );
    assert_eq!(
        judge_paragraph(ruleset, EntityType::Service, "02:00", gateway),
        NoiseVerdict::Suppress
    );
    // 版本键下的四段数字、带日期的路径：同一个候选的两种读法按块种类与键名分开
    assert_eq!(
        judge_paragraph(ruleset, EntityType::Ip, "1.2.3.4", "version = 1.2.3.4"),
        NoiseVerdict::Suppress
    );
    assert_eq!(
        judge_paragraph(ruleset, EntityType::Ip, "1.2.3.4", "address = 1.2.3.4"),
        NoiseVerdict::Keep
    );
}

/// XML 的命名空间与 Schema 位置（`xmlns:xsi`、`xsi:schemaLocation`、`targetNamespace` 属性里的地址）只说明数据格式，
/// 不是客户的资产；仓库地址、正文里的网址与 IP 不受影响。
#[test]
fn ext_008_xml_namespace_uri_suppresses() {
    let ruleset = builtin_ruleset();
    clairmap_rules::noise::take_suppressed_by_filter();
    let blocks = [
        InputBlock::key_value(
            common::leak("blk_0"),
            "project[0].@xmlns:xsi",
            "http://www.w3.org/2001/XMLSchema-instance",
        ),
        InputBlock::key_value(
            common::leak("blk_1"),
            "project[0].@xsi:schemaLocation",
            "http://maven.apache.org/POM/4.0.0 http://maven.apache.org/xsd/maven-4.0.0.xsd",
        ),
        InputBlock::key_value(
            common::leak("blk_2"),
            "model[0].@targetNamespace",
            "https://schema.pengyu.example/model/v1",
        ),
    ];
    let extraction = run(ruleset, &blocks);
    assert!(
        extraction.mentions.is_empty(),
        "命名空间与 Schema 位置里的地址不产出提及（{} 条）",
        extraction.mentions.len()
    );
    let suppressed = clairmap_rules::noise::take_suppressed_by_filter();
    // 网址候选由 xml_namespace_uri 压掉；顺带产出的域名候选（路径里带扩展名的、maven.apache.org 这类反向域名）
    // 由文件名与包名两个过滤器先压掉。
    let by_namespace = suppressed
        .iter()
        .find(|(name, _)| *name == "xml_namespace_uri")
        .map(|(_, count)| *count)
        .unwrap_or(0);
    assert!(
        by_namespace >= 3,
        "三块里的网址候选都由 xml_namespace_uri 压掉：{suppressed:?}"
    );
    assert!(
        suppressed.iter().all(|(name, _)| {
            matches!(
                *name,
                "xml_namespace_uri" | "java_package" | "filename_like_domain"
            )
        }),
        "{suppressed:?}"
    );
}

#[test]
fn ext_008_xml_namespace_uri_keeps_true_value() {
    let ruleset = builtin_ruleset();
    let blocks = [
        InputBlock::key_value(
            common::leak("blk_0"),
            "project[0].repositories[0].repository[0].url[0]",
            "https://nexus.pengyu.example/repository/public/",
        ),
        InputBlock::paragraph(
            common::leak("blk_1"),
            "上线后访问 https://www.w3.org/2001/XMLSchema-instance 上的说明",
        ),
        InputBlock::key_value(common::leak("blk_2"), "config[0].@gateway", "10.20.0.8"),
    ];
    let extraction = run(ruleset, &blocks);
    assert_eq!(
        extraction
            .mentions
            .iter()
            .filter(|mention| mention.entity_type == EntityType::Url)
            .count(),
        2,
        "仓库地址与正文里的网址保留"
    );
    assert_eq!(
        extraction
            .mentions
            .iter()
            .filter(|mention| mention.entity_type == EntityType::Ip)
            .count(),
        1,
        "普通属性里的地址保留"
    );
}

/// 半角冒号前面是汉字、全角标点、不换行空格、表情符号的：引擎不许崩，地址和网段照样认得出。
#[test]
fn ext_008_multibyte_before_ascii_colon_keeps_the_address() {
    let ruleset = builtin_ruleset();
    for prefix in [
        "管理地址",
        "服务器IP",
        "，ip",
        "（ip",
        "【ip",
        "“ip",
        "网关”",
        "网关）",
        "地址\u{a0}",
        "地址\u{3000}",
        "地址😀",
        "ＩＰ",
        "é",
    ] {
        for (entity_type, value) in [
            (EntityType::Ip, "10.2.3.4"),
            (EntityType::Cidr, "10.2.3.0/24"),
        ] {
            let line = format!("{prefix}:{value}");
            let extraction = lines(ruleset, &[&line]);
            assert_eq!(
                mentions_of(&extraction, entity_type, value).len(),
                1,
                "{line:?} 应认出 {entity_type:?}"
            );
        }
    }
}

/// 内置规则的样例拆开，标点随机换成全角或半角、随机挨着汉字和别的多字节字符放：一次都不许崩。
/// 种子固定，失败时按提示里的序号重放。
#[test]
fn ext_008_random_width_and_neighbours_never_panic() {
    const SWAPS: &[(&str, &str)] = &[
        (":", "："),
        (",", "，"),
        ("(", "（"),
        (")", "）"),
        ("[", "【"),
        ("]", "】"),
        (" ", "\u{3000}"),
        (".", "．"),
        ("=", "＝"),
        ("/", "／"),
        ("@", "＠"),
        ("-", "－"),
    ];
    const NEIGHBOURS: &[&str] = &[
        "址", "，", "（", "】", "“", "”", "Ａ", "😀", "é", "e\u{301}", "İ", "\u{a0}", "\u{200b}",
        "𠮷", ":", ".", "/", "=", "@", "-", " ", "v", "0",
    ];
    fn collect(value: &toml::Value, seeds: &mut Vec<String>) {
        match value {
            toml::Value::Table(table) => {
                for (key, inner) in table {
                    match inner {
                        toml::Value::String(text) if key == "text" && text.len() < 2_000 => {
                            seeds.push(text.clone());
                        }
                        _ => collect(inner, seeds),
                    }
                }
            }
            toml::Value::Array(items) => items.iter().for_each(|item| collect(item, seeds)),
            _ => {}
        }
    }
    let ruleset = builtin_ruleset();
    let mut seeds = Vec::new();
    for (file, text) in builtin::packs() {
        let pack: toml::Value = toml::from_str(text).unwrap_or_else(|_| panic!("{file} 读不出"));
        collect(&pack, &mut seeds);
    }
    assert!(seeds.len() > 500, "内置样例只收到 {} 段", seeds.len());
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % n as u64).expect("小于 n")
    };
    for round in 0..4_000 {
        let mut text = seeds[below(seeds.len())].clone();
        for _ in 0..=below(4) {
            let (half, full) = SWAPS[below(SWAPS.len())];
            let times = 1 + below(3);
            text = if below(2) == 0 {
                text.replacen(half, full, times)
            } else {
                text.replacen(full, half, times)
            };
            // 一半的机会专往标点前面插：切字符串的代码多半是从标点往回找。
            let on_mark = below(2) == 0;
            let places: Vec<usize> = text
                .char_indices()
                .filter(|(_, c)| !on_mark || c.is_ascii_punctuation())
                .map(|(at, _)| at)
                .collect();
            let at = if places.is_empty() {
                0
            } else {
                places[below(places.len())]
            };
            text.insert_str(at, NEIGHBOURS[below(NEIGHBOURS.len())]);
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            lines(ruleset, &[&text]);
        }));
        assert!(result.is_ok(), "第 {round} 段崩了：{text:?}");
    }
}
