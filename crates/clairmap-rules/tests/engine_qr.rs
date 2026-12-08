//! `qr_code` 块的抽取（ADR-0039 D98 第 6 点；PRS-014「解码出的内容按其类型入库」的提及随切片 8）：文本照常进正则与
//! 关键词匹配，认得出的键值形态（WIFI、MECARD、vCard、otpauth）另拆成键值对走键值匹配器（`engine::qr`）。
//! 每种形态一条正例、一条反例；样例文本写成二维码内容时整段是 `qr_code` 块。

mod common;

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;
use clairmap_rules::engine::Ruleset;
use clairmap_rules::pack::LoadReport;

use common::*;

/// 二维码各形态的键值规则，加一条 URL 正则规则与一条关键词规则（证明文本本身照常匹配）。
const QR_RULES: &str = r#"
[[rules]]
id = "wifi_psk"
name = "Wi-Fi 口令"
category = "credential"
severity = "high"
produces = "credential"
confidence = 0.8
[rules.matcher]
type = "key_value"
keys = ["p"]
key_pattern = '^wifi[.]P$'
[[rules.attributes]]
name = "credential_kind"
value = "psk"
[[rules.examples.positive]]
text = "WIFI:T:WPA;S:Guest-5G;P:Correct-Horse-9;;"
expect = "Correct-Horse-9"
expect_normalized = "Correct-Horse-9"
expect_attributes = [{ name = "credential_kind", value = "psk" }]
[[rules.examples.negative]]
text = "WIFI:T:nopass;S:Guest-5G;;"

[[rules]]
id = "otpauth_secret"
name = "一次性口令的种子"
category = "credential"
severity = "high"
produces = "credential"
confidence = 0.8
validators = ["base32"]
[rules.matcher]
type = "key_value"
keys = ["secret"]
key_pattern = '^otpauth[.]secret$'
[[rules.attributes]]
name = "credential_kind"
value = "otp_seed"
[[rules.examples.positive]]
text = "otpauth://totp/Example:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Example"
expect = "JBSWY3DPEHPK3PXP"
expect_attributes = [{ name = "credential_kind", value = "otp_seed" }]
[[rules.examples.negative]]
text = "otpauth://totp/Example:alice@example.com?issuer=Example"

[[rules]]
id = "vcard_tel"
name = "名片里的手机号"
category = "identity"
severity = "medium"
produces = "phone"
validators = ["phone"]
[rules.matcher]
type = "key_value"
keys = ["tel"]
key_pattern = '^vcard[.]TEL$'
[[rules.examples.positive]]
text = "BEGIN:VCARD\nTEL;TYPE=CELL:+8613800138000\nEND:VCARD"
expect = "+8613800138000"
expect_normalized = "+8613800138000"
[[rules.examples.negative]]
text = "BEGIN:VCARD\nTEL;TYPE=CELL:010-12345678\nEND:VCARD"

[[rules]]
id = "vcard_email"
name = "名片里的邮箱"
category = "identity"
severity = "medium"
produces = "email"
validators = ["email"]
[rules.matcher]
type = "key_value"
keys = ["email"]
key_pattern = '^vcard[.]EMAIL$'
[[rules.examples.positive]]
text = "BEGIN:VCARD\nEMAIL;TYPE=INTERNET:john.doe@example.com\nEND:VCARD"
expect = "john.doe@example.com"
[[rules.examples.negative]]
text = "BEGIN:VCARD\nEMAIL:john.doe\nEND:VCARD"

[[rules]]
id = "mecard_url"
name = "MECARD 里的网址"
category = "web"
severity = "low"
produces = "url"
validators = ["url"]
[rules.matcher]
type = "key_value"
keys = ["url"]
key_pattern = '^mecard[.]URL$'
[[rules.examples.positive]]
text = "MECARD:N:Doe,John;URL:https://example.com/x;;"
expect = "https://example.com/x"
expect_normalized = "https://example.com/x"
[[rules.examples.negative]]
text = "MECARD:N:Doe,John;URL:example.com;;"

[[rules]]
id = "query_token"
name = "查询串令牌"
category = "credential"
severity = "high"
produces = "credential"
[rules.matcher]
type = "key_value"
keys = ["token"]
[[rules.examples.negative]]
text = "https://example.com/cb?token=abc"

[[rules]]
id = "url"
name = "URL"
category = "network"
severity = "info"
produces = "url"
confidence = 0.65
validators = ["url"]
[rules.matcher]
type = "regex"
pattern = "(?P<v>https?://[0-9A-Za-z.-]+(?:/[!-~]*)?)"
value_group = "v"
[[rules.examples.positive]]
text = "https://example.com/a"
expect = "https://example.com/a"
[[rules.examples.negative]]
text = "example.com/a"

[[rules]]
id = "login_keyword"
name = "登录二维码"
category = "web"
severity = "info"
tags = ["qr_login"]
[rules.matcher]
type = "keywords"
terms = ["扫码登录"]
"#;

fn qr_ruleset() -> (Ruleset, LoadReport) {
    let (ruleset, report) = compile(&[test_pack(QR_RULES)]);
    assert!(
        report.errors.is_empty() && warnings_except_samples(&report).is_empty(),
        "{:?} {:?}",
        report.errors,
        report.warnings
    );
    (ruleset, report)
}

fn qr(text: &'static str) -> InputBlock<'static> {
    InputBlock::paragraph("blk_qr", text).kind(BlockKind::QrCode)
}

fn of_rule<'a>(
    extraction: &'a clairmap_rules::engine::Extraction,
    rule: &str,
) -> Vec<&'a clairmap_rules::engine::CandidateMention> {
    let reference = format!("example.test/{rule}");
    extraction
        .mentions
        .iter()
        .filter(|mention| mention.rule == reference)
        .collect()
}

#[test]
fn ext_002_qr_wifi_password_is_a_credential_and_open_networks_are_not() {
    let (ruleset, _) = qr_ruleset();
    // 正例：WIFI 的 P 字段是口令（credential_kind 取词表里的 psk：Wi-Fi 的预共享密钥）。
    let text = leak("WIFI:T:WPA;S:Guest-5G;P:Correct-Horse-9;H:true;;");
    let extraction = run(&ruleset, &[qr(text)]);
    let credentials = of_rule(&extraction, "wifi_psk");
    assert_eq!(credentials.len(), 1, "一个 WIFI 二维码一条口令提及");
    let mention = credentials[0];
    assert_eq!(mention.entity_type, EntityType::Credential);
    assert_eq!(mention.block_id, "blk_qr");
    assert_eq!(
        mention.span,
        Span {
            start: text.find("Correct-Horse-9").expect("值的位置") as u32,
            end: (text.find("Correct-Horse-9").expect("值的位置") + "Correct-Horse-9".len()) as u32,
        },
        "区间是值在二维码块里的原文"
    );
    assert_eq!(mention.raw, "Correct-Horse-9");
    assert_eq!(mention.normalized.as_deref(), Some("Correct-Horse-9"));
    assert_eq!(attr(&mention.attributes, "credential_kind"), Some("psk"));
    assert!(near(mention.confidence, 0.7), "0.8 减去没有校验器的 0.1");
    assert_eq!(extraction.mentions.len(), 1, "T、S、H 字段没有规则要");

    // 反例：开放网络没有口令字段，不产出。
    let extraction = run(&ruleset, &[qr("WIFI:T:nopass;S:Guest-5G;H:false;;")]);
    assert!(of_rule(&extraction, "wifi_psk").is_empty());
    // 反例：口令字段为空。
    let extraction = run(&ruleset, &[qr("WIFI:T:WPA;S:Guest-5G;P:;;")]);
    assert!(of_rule(&extraction, "wifi_psk").is_empty());
    // 反例：同样的文字在普通块里不拆（拆分只对 `qr_code` 块做）。
    let extraction = run(
        &ruleset,
        &[InputBlock::paragraph(
            "blk_p",
            "WIFI:T:WPA;S:Guest-5G;P:Correct-Horse-9;;",
        )],
    );
    assert!(extraction.mentions.is_empty());
}

#[test]
fn ext_002_qr_escaped_value_is_unescaped_and_raw_keeps_the_written_form() {
    let (ruleset, _) = qr_ruleset();
    let text = leak(r"WIFI:T:WPA;S:pa\;ss;P:ab\;cd\\ef;;");
    let extraction = run(&ruleset, &[qr(text)]);
    let credentials = of_rule(&extraction, "wifi_psk");
    assert_eq!(credentials.len(), 1);
    assert_eq!(credentials[0].raw, r"ab\;cd\\ef", "原文是转义写法");
    assert_eq!(
        credentials[0].normalized.as_deref(),
        Some("ab;cd\\ef"),
        "交给规范化的是去掉转义的值"
    );
    assert_eq!(
        &text[credentials[0].span.start as usize..credentials[0].span.end as usize],
        r"ab\;cd\\ef"
    );
}

#[test]
fn ext_002_qr_otpauth_secret_is_a_credential_with_kind_otp_seed() {
    let (ruleset, _) = qr_ruleset();
    // 正例：otpauth 的 secret 是一次性口令的种子：credential（静态秘密），细分 otp_seed。
    let text =
        leak("otpauth://totp/Example:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Example");
    let extraction = run(&ruleset, &[qr(text)]);
    let mentions = of_rule(&extraction, "otpauth_secret");
    assert_eq!(mentions.len(), 1);
    assert_eq!(mentions[0].entity_type, EntityType::Credential);
    assert_eq!(mentions[0].raw, "JBSWY3DPEHPK3PXP");
    assert_eq!(
        attr(&mentions[0].attributes, "credential_kind"),
        Some("otp_seed")
    );
    assert_eq!(
        &text[mentions[0].span.start as usize..mentions[0].span.end as usize],
        "JBSWY3DPEHPK3PXP",
        "区间是百分号解码之前的原文"
    );
    assert!(near(mentions[0].confidence, 0.8), "有校验器不减扣");
    assert_eq!(
        extraction
            .mentions
            .iter()
            .filter(|mention| mention.entity_type == EntityType::Credential)
            .count(),
        1,
        "otpauth 的整段不是一个带令牌的 URL 提及以外的凭据；type、label、issuer 没有规则要"
    );

    // 反例：没有 secret 参数；参数值不是 Base32；参数值为空。
    for text in [
        "otpauth://totp/Example:alice@example.com?issuer=Example",
        "otpauth://totp/Example:alice@example.com?secret=not-base32!",
        "otpauth://totp/Example:alice@example.com?secret=",
    ] {
        let extraction = run(&ruleset, &[qr(leak(text))]);
        assert!(
            of_rule(&extraction, "otpauth_secret").is_empty(),
            "{text:?}"
        );
    }
}

#[test]
fn ext_002_qr_vcard_tel_and_email() {
    let (ruleset, _) = qr_ruleset();
    // 正例：vCard 的 TEL、EMAIL 属性各产出一条，区间是各自属性行里的值。
    let text = leak(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Doe;John;;Mr.\r\nFN:John Doe\r\nitem1.TEL;TYPE=CELL:+86 138-0013-8000\r\nEMAIL;TYPE=INTERNET:john.doe@example.com\r\nEND:VCARD\r\n",
    );
    let extraction = run(&ruleset, &[qr(text)]);
    let phones = of_rule(&extraction, "vcard_tel");
    let emails = of_rule(&extraction, "vcard_email");
    assert_eq!(phones.len(), 1, "分组前缀与参数不进键路径");
    assert_eq!(emails.len(), 1);
    assert_eq!(phones[0].entity_type, EntityType::Phone);
    assert_eq!(phones[0].raw, "+86 138-0013-8000");
    assert_eq!(phones[0].normalized.as_deref(), Some("+8613800138000"));
    assert_eq!(
        &text[phones[0].span.start as usize..phones[0].span.end as usize],
        "+86 138-0013-8000"
    );
    assert_eq!(
        emails[0].normalized.as_deref(),
        Some("john.doe@example.com")
    );
    assert_eq!(extraction.mentions.len(), 2, "N、FN、VERSION 没有规则要");

    // 反例：座机号过不了手机号的校验器；没有 `@` 的邮箱过不了校验器。
    let extraction = run(
        &ruleset,
        &[qr(leak(
            "BEGIN:VCARD\nTEL;TYPE=WORK;VOICE:010-12345678\nEMAIL:john.doe\nEND:VCARD",
        ))],
    );
    assert!(extraction.mentions.is_empty());
    // 反例：第一行不是 BEGIN:VCARD 的文本不按 vCard 拆。
    let extraction = run(
        &ruleset,
        &[qr(leak("TEL:+8613800138000\nEMAIL:john.doe@example.com"))],
    );
    assert!(extraction.mentions.is_empty());
}

#[test]
fn ext_002_qr_mecard_url() {
    let (ruleset, _) = qr_ruleset();
    // 正例：MECARD 的 URL 字段。
    let extraction = run(
        &ruleset,
        &[qr(
            "MECARD:N:Doe,John;TEL:13800138000;URL:https://example.com/x;;",
        )],
    );
    let urls = of_rule(&extraction, "mecard_url");
    assert_eq!(urls.len(), 1);
    assert_eq!(urls[0].entity_type, EntityType::Url);
    assert_eq!(urls[0].raw, "https://example.com/x");
    assert_eq!(urls[0].normalized.as_deref(), Some("https://example.com/x"));

    // 反例：没有 scheme 的主机名过不了 URL 校验器。
    let extraction = run(&ruleset, &[qr("MECARD:N:Doe,John;URL:example.com;;")]);
    assert!(of_rule(&extraction, "mecard_url").is_empty());
}

#[test]
fn ext_002_qr_text_still_matches_regex_and_keywords_but_urls_are_not_split() {
    let (ruleset, _) = qr_ruleset();
    // 正例：二维码里是一个普通 URL：正则规则照常产出 url，关键词规则照常打标签。
    let extraction = run(&ruleset, &[qr("https://example.com/cb?token=abc 扫码登录")]);
    let urls = of_rule(&extraction, "url");
    assert_eq!(urls.len(), 1, "二维码的文本照常进正则匹配");
    assert_eq!(urls[0].raw, "https://example.com/cb?token=abc");
    assert_eq!(
        extraction
            .tags
            .iter()
            .map(|tag| tag.tag.as_str())
            .collect::<Vec<_>>(),
        ["qr_login"],
        "二维码的文本照常进关键词匹配"
    );
    // 反例：URL 不是键值形态，查询串的 token 不拆给键值规则。
    assert!(of_rule(&extraction, "query_token").is_empty());
    // 反例：纯文本也不拆。
    let extraction = run(&ruleset, &[qr("扫码登录 token=abc")]);
    assert!(of_rule(&extraction, "query_token").is_empty());
}

#[test]
fn ext_005_qr_samples_run_on_a_qr_code_block_and_test_text_recognizes_the_form() {
    let (ruleset, report) = qr_ruleset();
    // 样例文本写成二维码内容时整段是一个 `qr_code` 块：键值规则的正、负样例照常核对。
    let samples = ruleset.run_samples("example.test");
    assert!(samples.failed.is_empty(), "{:?}", samples.failed);
    let expected: usize = report
        .warnings
        .iter()
        .filter(|warning| {
            warning.code == clairmap_contracts::rule_cmd::PackIssueCode::MissingSamples
        })
        .count();
    assert_eq!(
        expected, 2,
        "查询串令牌规则只带了负样例、关键词规则没有样例"
    );
    assert_eq!(samples.passed, 13);

    // `rule test --text` 给一段二维码内容：按 `qr_code` 块跑。
    let hits = ruleset.test_text("example.test/wifi_psk", "WIFI:T:WPA;S:x;P:y;;");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].raw, "y");
    let hits = ruleset.test_text(
        "example.test/otpauth_secret",
        "otpauth://hotp/Bob?secret=JBSWY3DPEHPK3PXP",
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].raw, "JBSWY3DPEHPK3PXP");
}
