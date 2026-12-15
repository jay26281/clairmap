//! 规则匹配的行为：命名捕获组、上下文、排除、关键词、嵌套、掩码、裸端口、去重、示例值、跨块、键值、预算。

mod common;

use std::time::{Duration, Instant};

use clairmap_contracts::ir::{BlockKind, TextOrigin};
use clairmap_contracts::ontology::EntityType;
use clairmap_rules::engine::{Budget, ExtractError};

use common::*;

const IP_RULE: &str = r#"
[[rules]]
id = "ip"
name = "ip"
category = "network"
severity = "low"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
[[rules.examples.positive]]
text = "192.0.2.1"
[[rules.examples.negative]]
text = "no address here"
"#;

#[test]
fn ext_002_regex_named_group_maps_value() {
    let pack = test_pack(
        r#"
[[rules]]
id = "login"
name = "login"
category = "identity"
severity = "medium"
produces = "account"
confidence = 0.7
[rules.matcher]
type = "regex"
pattern = "(?P<kind>user(?:name)?|login)[ \t]*=[ \t]*(?P<v>[^ \t\r\n]+)"
value_group = "v"
[[rules.attributes]]
name = "account_kind"
value = "ssh"
[[rules.attributes]]
name = "status"
group = "kind"
[[rules.examples.positive]]
text = "login = root@example"
[[rules.examples.negative]]
text = "no assignment"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(
        report.errors.is_empty() && report.warnings.is_empty(),
        "{:?}",
        report.errors
    );
    let text = "login = root@example and username = admin";
    let extraction = lines(&ruleset, &[text]);
    let mut mentions = extraction.mentions;
    mentions.sort_by_key(|mention| mention.span.start);
    assert_eq!(mentions.len(), 2);
    assert_eq!(mentions[0].raw, "root@example", "抽取值是命名组，不含键");
    assert_eq!(
        mentions[0].span.start as usize,
        text.find("root@example").unwrap()
    );
    assert_eq!(mentions[0].entity_type, EntityType::Account);
    assert_eq!(
        attr(&mentions[0].attributes, "status"),
        Some("login"),
        "属性取自捕获组"
    );
    assert_eq!(
        attr(&mentions[0].attributes, "account_kind"),
        Some("ssh"),
        "静态属性"
    );
    assert!(
        near(mentions[0].confidence, 0.6),
        "0.7 减去没有校验器的 0.1"
    );
    assert_eq!(mentions[1].raw, "admin");
    assert_eq!(
        attr(&mentions[1].attributes, "status"),
        Some("username"),
        "可选的 name 被贪婪地收进捕获组"
    );
    assert_eq!(mentions[1].rule, "example.test/login");
    // `@example` 是短主机名、不是全局主机键，近邻里也没有可以当系统标识的主机或服务：规范值是文档内未知的。
    assert_eq!(
        mentions[0].normalized.as_deref(),
        Some("?doc:doc_test#root")
    );
    assert_eq!(
        mentions[1].normalized.as_deref(),
        Some("?doc:doc_test#admin")
    );
    assert_eq!(
        mentions[0].canon_v,
        Some(clairmap_contracts::ontology::CANON_VERSION)
    );
    assert_eq!(extraction.stats.candidates, 2);
}

#[test]
fn ext_002_context_required_and_weight() {
    let pack = test_pack(
        r#"
[[rules]]
id = "jdbc"
name = "jdbc"
category = "credential"
severity = "medium"
produces = "connection_string"
[rules.matcher]
type = "regex"
pattern = "jdbc:[a-z]+://[0-9A-Za-z.-]+(?::[0-9]+)?(?:/[0-9A-Za-z._-]*)?"
[rules.context]
required = ["DataSource", "数据库"]
keywords = ["mysql", "spring"]
window = 64
weight = 0.2
[[rules.examples.positive]]
text = "DataSource：jdbc:mysql://192.0.2.5/db"
[[rules.examples.negative]]
text = "jdbc:mysql://192.0.2.5/db"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    // 必需词出现（不分 ASCII 大小写）、加权词在窗口内：0.5 − 0.1 + 0.2。
    let extraction = lines(
        &ruleset,
        &["DataSource（MySQL 驱动）：jdbc:mysql://192.0.2.5/db"],
    );
    assert_eq!(extraction.mentions.len(), 1);
    assert!(
        near(extraction.mentions[0].confidence, 0.6),
        "{}",
        extraction.mentions[0].confidence
    );
    assert_eq!(extraction.mentions[0].raw, "jdbc:mysql://192.0.2.5/db");
    // 必需词出现、加权词不在：0.4。
    let extraction = lines(
        &ruleset,
        &["DataSource 配置：jdbc:postgresql://192.0.2.5/db"],
    );
    assert_eq!(extraction.mentions.len(), 1);
    assert!(near(extraction.mentions[0].confidence, 0.4));
    // 没有必需词：不产出。
    let extraction = lines(&ruleset, &["连接串 jdbc:mysql://192.0.2.5/db"]);
    assert!(extraction.mentions.is_empty());
    assert_eq!(extraction.stats.candidates, 0, "上下文不满足的命中不算候选");
    // 命中自身不算窗口：加权词得在命中之外。
    let extraction = lines(&ruleset, &["数据库配置里写着 jdbc:mysql://192.0.2.5/db"]);
    assert_eq!(extraction.mentions.len(), 1);
    assert!(near(extraction.mentions[0].confidence, 0.4));
    // 加权词超出窗口（64 字节），必需词在命中之后的窗口里。
    let filler = "x".repeat(100);
    let extraction = lines(
        &ruleset,
        &[&format!("spring {filler} jdbc:mysql://192.0.2.5/db 数据库")],
    );
    assert_eq!(extraction.mentions.len(), 1);
    assert!(near(extraction.mentions[0].confidence, 0.4));
}

#[test]
fn ext_002_exclude_list() {
    let pack = test_pack(
        r#"
[[rules]]
id = "pw"
name = "pw"
category = "credential"
severity = "high"
produces = "credential"
exclude = ["^(?i:root|admin)$", "^[*]{3,}$"]
[rules.matcher]
type = "regex"
pattern = "(?i)password[ \t]*=[ \t]*(?P<v>[^ \t\r\n]+)"
value_group = "v"
[[rules.examples.positive]]
text = "password = Admin@123"
[[rules.examples.negative]]
text = "password = root"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(
        report.errors.is_empty() && warnings_except_samples(&report).is_empty(),
        "{:?} {:?}",
        report.errors,
        report.warnings
    );
    let extraction = lines(
        &ruleset,
        &["password = root\npassword = Admin@123\npassword = ***\npassword = Service#2026"],
    );
    let raws: Vec<&str> = extraction
        .mentions
        .iter()
        .map(|mention| mention.raw.as_str())
        .collect();
    assert_eq!(raws, ["Admin@123", "Service#2026"]);
    assert_eq!(extraction.stats.candidates, 2, "被排除的命中不是候选");
}

#[test]
fn ext_001_keywords_case_and_whole_word() {
    let pack = test_pack(
        r#"
[[rules]]
id = "accounts"
name = "accounts"
category = "identity"
severity = "low"
produces = "account"
[rules.matcher]
type = "keywords"
terms = ["root", "admin"]
case_insensitive = true
whole_word = true
[[rules.examples.positive]]
text = "Root login"
[[rules.examples.negative]]
text = "chroot"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let text = "Root login as admin, chroot failed, root_x and ROOT.";
    let extraction = lines(&ruleset, &[text]);
    let found: Vec<&str> = extraction
        .mentions
        .iter()
        .map(|mention| &text[mention.span.start as usize..mention.span.end as usize])
        .collect();
    assert_eq!(
        found,
        ["Root", "admin", "ROOT"],
        "ASCII 不分大小写；chroot 与 root_x 里不算整词"
    );
    assert!(
        extraction
            .mentions
            .iter()
            .all(|mention| mention.entity_type == EntityType::Account)
    );
    assert!(near(extraction.mentions[0].confidence, 0.4));

    // 不要求整词。
    let pack = test_pack(
        r#"
[[rules]]
id = "accounts"
name = "accounts"
category = "identity"
severity = "low"
produces = "account"
[rules.matcher]
type = "keywords"
terms = ["root", "admin"]
case_insensitive = true
"#,
    );
    let (ruleset, _) = compile(&[pack]);
    let extraction = lines(&ruleset, &[text]);
    let mut found: Vec<&str> = extraction
        .mentions
        .iter()
        .map(|mention| &text[mention.span.start as usize..mention.span.end as usize])
        .collect();
    found.sort_unstable();
    assert_eq!(found, ["ROOT", "Root", "admin", "root", "root"]);

    // 区分大小写。
    let pack = test_pack(
        r#"
[[rules]]
id = "accounts"
name = "accounts"
category = "identity"
severity = "low"
produces = "account"
[rules.matcher]
type = "keywords"
terms = ["Root"]
case_insensitive = false
whole_word = true
"#,
    );
    let (ruleset, _) = compile(&[pack]);
    let extraction = lines(&ruleset, &[text]);
    assert_eq!(extraction.mentions.len(), 1);
    assert_eq!(extraction.mentions[0].raw, "Root");
    assert_eq!(extraction.mentions[0].span.start, 0);
    assert_eq!(extraction.mentions[0].span.end, 4);
}

#[test]
fn ext_001_keywords_fullwidth_text_is_normalized_before_matching() {
    // 裁决 V5：全角 ASCII 换半角后匹配，区间映射回原文。
    let pack = test_pack(
        r#"
[[rules]]
id = "pw"
name = "pw"
category = "credential"
severity = "medium"
produces = "credential"
[rules.matcher]
type = "keywords"
terms = ["password"]
case_insensitive = true
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let text = "Ｐａｓｓｗｏｒｄ：Admin123";
    let extraction = lines(&ruleset, &[text]);
    assert_eq!(extraction.mentions.len(), 1);
    assert_eq!(extraction.mentions[0].raw, "Ｐａｓｓｗｏｒｄ");
    assert_eq!(
        extraction.mentions[0].span,
        clairmap_contracts::common::Span { start: 0, end: 24 }
    );
    // 词典里的全角词条在加载时归一，能命中半角文本。
    let dictionary = dictionary(
        r#"
format_version = 1
id = "example.words"
name = "words"
version = "1.0.0"
kind = "keywords"
produces = "credential"
case_insensitive = true
[[entries]]
key = "ＡＫＩＡ"
"#,
    );
    let empty = test_pack("");
    let (ruleset, _) = compile_with(
        &[(
            empty,
            clairmap_rules::pack::PackOrigin::Imported { signed: true },
        )],
        &std::collections::BTreeSet::new(),
        vec![dictionary],
    );
    let extraction = lines(&ruleset, &["key akia here"]);
    assert_eq!(extraction.mentions.len(), 1);
    assert_eq!(extraction.mentions[0].raw, "akia");
    assert_eq!(extraction.mentions[0].rule, "dict/example.words");
}

#[test]
fn ext_001_keyword_dictionary_synthesized_rule() {
    let dictionary = dictionary(
        r#"
format_version = 1
id = "example.accounts"
name = "accounts"
version = "1.0.0"
kind = "keywords"
produces = "account"
case_insensitive = true
whole_word = true
[[entries]]
key = "svc-backup"
[[entries]]
key = "deploy"
[[entries]]
key = "readonly"
attributes = [{ name = "account_kind", value = "service" }]
"#,
    );
    let empty = test_pack("");
    let origin = clairmap_rules::pack::PackOrigin::Imported { signed: true };
    // 没有规则引用它：合成 dict/<词典 ID>。
    let (ruleset, report) = compile_with(
        &[(empty.clone(), origin)],
        &std::collections::BTreeSet::new(),
        vec![dictionary.clone()],
    );
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let extraction = lines(&ruleset, &["run as DEPLOY, then svc-backup and deploy2"]);
    assert_eq!(extraction.mentions.len(), 2);
    assert!(
        extraction
            .mentions
            .iter()
            .all(|mention| mention.rule == "dict/example.accounts")
    );
    assert!(
        extraction
            .mentions
            .iter()
            .all(|mention| mention.entity_type == EntityType::Account)
    );
    assert!(near(extraction.mentions[0].confidence, 0.4), "没有校验器");
    let readonly = lines(&ruleset, &["readonly"]);
    assert_eq!(
        attr(&readonly.mentions[0].attributes, "account_kind"),
        Some("service"),
        "词条的属性"
    );
    // 停用 dict/<词典 ID>。
    let (ruleset, _) = compile_with(
        &[(empty.clone(), origin)],
        &disabled(&["dict/example.accounts"]),
        vec![dictionary.clone()],
    );
    assert!(lines(&ruleset, &["run as DEPLOY"]).mentions.is_empty());
    // 被规则引用的词典不合成规则，词条进那条规则。
    let referencing = test_pack(
        r#"
[[rules]]
id = "accts"
name = "accts"
category = "identity"
severity = "low"
produces = "account"
[rules.matcher]
type = "keywords"
terms = ["operator"]
dictionary = "example.accounts"
"#,
    );
    let (ruleset, report) = compile_with(
        &[(referencing, origin)],
        &std::collections::BTreeSet::new(),
        vec![dictionary],
    );
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let extraction = lines(&ruleset, &["deploy and operator"]);
    assert_eq!(extraction.mentions.len(), 2);
    assert!(
        extraction
            .mentions
            .iter()
            .all(|mention| mention.rule == "example.test/accts")
    );
    assert_eq!(extraction.mentions[0].rule, "example.test/accts");
}

#[test]
fn ext_012_nested_children_have_parent() {
    let pack = test_pack(
        r#"
[[rules]]
id = "conn"
name = "conn"
category = "credential"
severity = "high"
produces = "connection_string"
max_len = 512
[rules.matcher]
type = "regex"
pattern = "(?P<scheme>[a-z][a-z0-9+]*)://(?P<user>[^:/@ \t]+):(?P<pw>[^@/ \t]+)@(?P<service>(?P<host>[0-9A-Za-z.-]+):(?P<port>[0-9]{2,5}))/(?P<db>[0-9A-Za-z_]+)"
[[rules.nested]]
type = "service"
group = "service"
relation = "points_to"
[[rules.nested]]
type = "credential"
group = "pw"
relation = "part_of"
[[rules.nested.attributes]]
name = "derived"
value = "true"
[[rules.nested]]
type = "database"
group = "db"
relation = "points_to"
[[rules.examples.positive]]
text = "mysql://app:Secret1@192.0.2.5:3306/orders"
[[rules.examples.negative]]
text = "mysql://192.0.2.5/orders"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(
        report.errors.is_empty() && warnings_except_samples(&report).is_empty(),
        "{:?} {:?}",
        report.errors,
        report.warnings
    );
    let text = "db=mysql://app:S3cret%40x@192.0.2.5:3306/orders";
    let extraction = lines(&ruleset, &[text]);
    assert_eq!(extraction.mentions.len(), 4);
    let main = extraction
        .mentions
        .iter()
        .find(|mention| mention.parent.is_none())
        .expect("主提及");
    assert_eq!(main.entity_type, EntityType::ConnectionString);
    assert_eq!(main.raw, "mysql://app:S3cret%40x@192.0.2.5:3306/orders");
    let children: Vec<_> = extraction
        .mentions
        .iter()
        .filter(|mention| mention.parent.is_some())
        .collect();
    assert_eq!(children.len(), 3);
    for child in &children {
        assert_eq!(child.parent.as_deref(), Some(main.id.as_str()));
        assert_eq!(child.rule, "example.test/conn");
        assert_ne!(child.id, main.id);
    }
    let service = children
        .iter()
        .find(|child| child.entity_type == EntityType::Service)
        .expect("service");
    assert_eq!(service.raw, "192.0.2.5:3306");
    assert_eq!(
        service.normalized.as_deref(),
        Some("192.0.2.5:3306/tcp"),
        "service 的规范值：主机在作用域里，原文只交给规范化端口"
    );
    assert_eq!(attr(&service.attributes, "nested_rel"), Some("points_to"));
    let credential = children
        .iter()
        .find(|child| child.entity_type == EntityType::Credential)
        .expect("credential");
    assert_eq!(credential.raw, "S3cret%40x");
    assert_eq!(attr(&credential.attributes, "nested_rel"), Some("part_of"));
    assert_eq!(attr(&credential.attributes, "derived"), Some("true"));
    let database = children
        .iter()
        .find(|child| child.entity_type == EntityType::Database)
        .expect("database");
    assert_eq!(database.raw, "orders");
    assert_eq!(
        &text[database.span.start as usize..database.span.end as usize],
        "orders",
        "子提及的区间落在主提及之内"
    );
    assert!(extraction.stats.candidates >= 4);
}

#[test]
fn ext_012_masked_value_is_partial() {
    let pack = test_pack(
        r#"
[[rules]]
id = "phone"
name = "phone"
category = "identity"
severity = "medium"
produces = "phone"
[rules.matcher]
type = "regex"
pattern = "(?:^|[^0-9])(?P<v>1[3-9][0-9*•×]{9})(?:[^0-9]|$)"
value_group = "v"
[[rules]]
id = "masked_id"
name = "masked_id"
category = "identity"
severity = "medium"
produces = "id_card"
[rules.matcher]
type = "regex"
pattern = "(?:^|[^0-9Xx])(?P<v>[0-9Xx]{15,18})(?:[^0-9Xx]|$)"
value_group = "v"
[[rules.attributes]]
name = "partial"
value = "true"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(
        report.errors.is_empty() && warnings_except_samples(&report).is_empty(),
        "{:?} {:?}",
        report.errors,
        report.warnings
    );
    let extraction = lines(
        &ruleset,
        &["手机 138****1234 备用 13912345678 证件 110101199001011234"],
    );
    let masked = extraction
        .mentions
        .iter()
        .find(|mention| mention.raw == "138****1234")
        .expect("掩码号");
    assert!(masked.partial);
    assert!(masked.normalized.is_none());
    assert_eq!(attr(&masked.attributes, "partial"), Some("true"));
    let plain = extraction
        .mentions
        .iter()
        .find(|mention| mention.raw == "13912345678")
        .expect("完整号");
    assert!(!plain.partial);
    assert_eq!(attr(&plain.attributes, "partial"), None);
    // 规则声明 partial：号码类之外的值也标掩码。
    let declared = extraction
        .mentions
        .iter()
        .find(|mention| mention.raw.starts_with("110101"))
        .expect("证件");
    assert!(declared.partial);
    assert_eq!(attr(&declared.attributes, "partial"), Some("true"));
    assert_eq!(extraction.mentions.len(), 3);
}

#[test]
fn ext_012_bare_port_unbound_and_bound_in_same_row() {
    let pack = test_pack(
        r#"
[[rules]]
id = "ip"
name = "ip"
category = "network"
severity = "low"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
[[rules]]
id = "port"
name = "port"
category = "network"
severity = "low"
produces = "service"
[rules.matcher]
type = "regex"
pattern = "(?:^|[^0-9.])(?P<v>[0-9]{1,5})(?:[^0-9.]|$)"
value_group = "v"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let blocks = [
        InputBlock::paragraph("blk_table", "").kind(BlockKind::Table {
            rows: 1,
            columns: 2,
        }),
        InputBlock::cell("blk_c0", 0, 0, "192.0.2.10", 0),
        InputBlock::cell("blk_c1", 0, 1, "8080", 0),
        InputBlock::paragraph("blk_alone", "listen 8080"),
    ];
    let extraction = run(&ruleset, &blocks);
    let ip = extraction
        .mentions
        .iter()
        .find(|mention| mention.entity_type == EntityType::Ip)
        .expect("ip");
    assert_eq!(ip.raw, "192.0.2.10");
    let services: Vec<_> = extraction
        .mentions
        .iter()
        .filter(|mention| mention.entity_type == EntityType::Service)
        .collect();
    assert_eq!(
        services.len(),
        3,
        "表行里的端口：一条 unbound、一条绑定后的；单独的端口：一条 unbound"
    );
    let unbound: Vec<_> = services
        .iter()
        .copied()
        .filter(|mention| mention.unbound)
        .collect();
    assert_eq!(unbound.len(), 2);
    for mention in &unbound {
        assert_eq!(attr(&mention.attributes, "unbound"), Some("true"));
        assert!(mention.parts.is_empty());
        assert_eq!(mention.raw, "8080");
    }
    let bound = services
        .iter()
        .copied()
        .find(|mention| !mention.unbound)
        .expect("绑定后的 service");
    assert_eq!(bound.raw, "8080\t192.0.2.10", "端口是主区间，主机进 parts");
    assert_eq!(bound.block_id, "blk_c1");
    assert_eq!(
        bound.span,
        clairmap_contracts::common::Span { start: 0, end: 4 }
    );
    assert_eq!(bound.parts.len(), 1);
    assert_eq!(bound.parts[0].block_id, "blk_c0");
    assert_eq!(
        bound.parts[0].span,
        clairmap_contracts::common::Span { start: 0, end: 10 }
    );
    assert_eq!(attr(&bound.attributes, "unbound"), None);
    assert_eq!(bound.normalized.as_deref(), Some("192.0.2.10:8080/tcp"));
    for mention in &unbound {
        assert_eq!(
            mention.normalized.as_deref(),
            Some("?doc:doc_test#8080/tcp"),
            "裸端口没有主机：文档内未知"
        );
    }
    assert_ne!(bound.id, unbound[0].id);
    // 绑定后的提及与被绑定的 unbound 提及主区间相同。
    let row_unbound = unbound
        .iter()
        .find(|mention| mention.block_id == "blk_c1")
        .expect("表行里的 unbound");
    assert_eq!(row_unbound.span, bound.span);
}

#[test]
fn ext_012_same_span_two_types_kept() {
    let ip = test_pack(IP_RULE);
    let host = test_pack_as(
        "example.other",
        r#"
[[rules]]
id = "host"
name = "host"
category = "network"
severity = "low"
produces = "host"
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
"#,
    );
    let (ruleset, report) = compile(&[ip, host]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let extraction = lines(&ruleset, &["host 192.0.2.1"]);
    assert_eq!(extraction.mentions.len(), 2);
    assert_eq!(extraction.mentions[0].span, extraction.mentions[1].span);
    assert_ne!(extraction.mentions[0].id, extraction.mentions[1].id);
    assert_eq!(extraction.stats.duplicates, 0);
    let types: Vec<EntityType> = {
        let mut types = extraction
            .mentions
            .iter()
            .map(|mention| mention.entity_type)
            .collect::<Vec<_>>();
        types.sort_by_key(|entity_type| format!("{entity_type:?}"));
        types
    };
    assert_eq!(types, [EntityType::Host, EntityType::Ip]);
}

#[test]
fn ext_012_duplicate_same_type_deterministic() {
    let pack = test_pack(
        r#"
[[rules]]
id = "a"
name = "a"
category = "network"
severity = "low"
produces = "ip"
confidence = 0.3
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
[[rules]]
id = "c"
name = "c"
category = "network"
severity = "low"
produces = "ip"
confidence = 0.9
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
[[rules]]
id = "b"
name = "b"
category = "network"
severity = "low"
produces = "ip"
confidence = 0.9
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let extraction = lines(&ruleset, &["192.0.2.1"]);
    assert_eq!(extraction.mentions.len(), 1);
    assert_eq!(
        extraction.mentions[0].rule, "example.test/b",
        "置信度相同取引用字典序小的"
    );
    assert!(near(extraction.mentions[0].confidence, 0.8));
    assert_eq!(extraction.stats.duplicates, 2);
    assert_eq!(extraction.stats.candidates, 3);
    // 不同包之间也一样：置信度高的留下。
    let low = test_pack_as(
        "example.a",
        r#"
[[rules]]
id = "ip"
name = "ip"
category = "network"
severity = "low"
produces = "ip"
confidence = 0.2
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
"#,
    );
    let high = test_pack_as(
        "example.b",
        r#"
[[rules]]
id = "ip"
name = "ip"
category = "network"
severity = "low"
produces = "ip"
confidence = 0.9
validators = ["ipv4"]
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
"#,
    );
    let (ruleset, _) = compile(&[low, high]);
    let extraction = lines(&ruleset, &["192.0.2.1"]);
    assert_eq!(extraction.mentions.len(), 1);
    assert_eq!(extraction.mentions[0].rule, "example.b/ip");
    assert!(
        near(extraction.mentions[0].confidence, 0.9),
        "有校验器不减 0.1"
    );
}

#[test]
fn ext_008_example_range_tags_and_caps_confidence() {
    let pack = test_pack(
        r#"
[[example_ranges]]
type = "access_key"
method = "exact"
value = "AKIAIOSFODNN7EXAMPLE"
description = "AWS 官方文档示例 AccessKey"
[[example_ranges]]
type = "ip"
method = "cidr"
value = "192.0.2.0/24"
description = "RFC 5737 文档地址段"
[[rules]]
id = "aws_ak"
name = "aws_ak"
category = "credential"
severity = "high"
produces = "access_key"
confidence = 0.9
[rules.matcher]
type = "regex"
pattern = "AKIA[0-9A-Z]{16}"
[[rules]]
id = "ip"
name = "ip"
category = "network"
severity = "low"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
"#,
    );
    let (ruleset, report) = compile(std::slice::from_ref(&pack));
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let extraction = lines(
        &ruleset,
        &["AKIAIOSFODNN7EXAMPLE AKIA0123456789ABCDEF 192.0.2.55 198.51.100.7"],
    );
    let example = extraction
        .mentions
        .iter()
        .find(|mention| mention.raw == "AKIAIOSFODNN7EXAMPLE")
        .expect("示例密钥");
    assert!(example.example);
    assert_eq!(attr(&example.attributes, "example"), Some("true"));
    assert!(near(example.confidence, 0.3), "示例值封顶 0.3");
    let real = extraction
        .mentions
        .iter()
        .find(|mention| mention.raw == "AKIA0123456789ABCDEF")
        .expect("另一个密钥");
    assert!(!real.example);
    assert!(near(real.confidence, 0.8));
    let doc_ip = extraction
        .mentions
        .iter()
        .find(|mention| mention.raw == "192.0.2.55")
        .expect("文档地址");
    assert!(doc_ip.example, "没有规范值时比原文");
    let other_ip = extraction
        .mentions
        .iter()
        .find(|mention| mention.raw == "198.51.100.7")
        .expect("另一个地址");
    assert!(!other_ip.example);
    assert!(near(other_ip.confidence, 0.4));
    // 示例值对别的包的规则一样生效。
    let other = test_pack_as(
        "example.other",
        r#"
[[rules]]
id = "ak"
name = "ak"
category = "credential"
severity = "high"
produces = "access_key"
confidence = 0.9
[rules.matcher]
type = "regex"
pattern = "AKIA[0-9A-Z]{16}"
"#,
    );
    let (ruleset, _) = compile(&[pack, other]);
    let extraction = lines(&ruleset, &["AKIAIOSFODNN7EXAMPLE"]);
    assert!(extraction.mentions.iter().all(|mention| mention.example));
}

#[test]
fn ext_002_match_spanning_adjacent_blocks_has_parts() {
    let pack = test_pack(
        r#"
[[rules]]
id = "url"
name = "url"
category = "web"
severity = "low"
produces = "url"
max_len = 256
[rules.matcher]
type = "regex"
pattern = "https?://[0-9A-Za-z.-]+(?:/[0-9A-Za-z._/-]*)?"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    // 两块在源文本里直接相接（没有分隔符）：一个 URL 被块边界分开。
    let blocks = [
        InputBlock::paragraph("blk_a", "see https://example.com/rep").source_span(0, 27),
        InputBlock::paragraph("blk_b", "orts/latest for details").source_span(27, 48),
        InputBlock::paragraph("blk_c", "and https://example.invalid/ok").source_span(48, 78),
    ];
    let extraction = run(&ruleset, &blocks);
    let spanning = extraction
        .mentions
        .iter()
        .find(|mention| mention.raw.contains('\t'))
        .expect("跨块的匹配");
    assert_eq!(spanning.raw, "https://example.com/rep\torts/latest");
    assert_eq!(spanning.block_id, "blk_a");
    assert_eq!(
        spanning.span,
        clairmap_contracts::common::Span { start: 4, end: 27 }
    );
    assert_eq!(spanning.parts.len(), 1);
    assert_eq!(spanning.parts[0].block_id, "blk_b");
    assert_eq!(
        spanning.parts[0].span,
        clairmap_contracts::common::Span { start: 0, end: 11 }
    );
    assert_eq!(
        extraction
            .mentions
            .iter()
            .filter(|mention| mention.raw.contains('\t'))
            .count(),
        1,
        "起点在 blk_c 的匹配留给它自己"
    );
    let whole = extraction
        .mentions
        .iter()
        .find(|mention| mention.block_id == "blk_c")
        .expect("整块内的匹配");
    assert_eq!(whole.raw, "https://example.invalid/ok");
    assert!(whole.parts.is_empty());
    assert_eq!(
        extraction.mentions.len(),
        2,
        "跨块的匹配只在起点所在的块产出一次"
    );
    assert_eq!(extraction.stats.candidates, 2);
    // 没有直接相接的段落之间有换行分隔符：URL 不能跨过去。
    let blocks = [
        InputBlock::paragraph("blk_a", "prefix https://example.com/rep"),
        InputBlock::paragraph("blk_b", "orts/latest"),
    ];
    let extraction = run(&ruleset, &blocks);
    let separate: Vec<&str> = extraction
        .mentions
        .iter()
        .map(|mention| mention.raw.as_str())
        .collect();
    assert_eq!(separate, ["https://example.com/rep"]);
    // 允许换行的模式能跨过去：分隔符进抽取值，不进原文（原文是各段用制表符接起来的）。
    let pem = test_pack(
        r#"
[[rules]]
id = "pem"
name = "pem"
category = "credential"
severity = "critical"
produces = "private_key"
max_len = 16384
[rules.matcher]
type = "regex"
pattern = "-----BEGIN [A-Z ]*PRIVATE KEY-----[^-]*-----END [A-Z ]*PRIVATE KEY-----"
"#,
    );
    let (ruleset, _) = compile(&[pem]);
    let blocks = [
        InputBlock::paragraph("blk_a", "-----BEGIN PRIVATE KEY-----"),
        InputBlock::paragraph("blk_b", "AAAA\n-----END PRIVATE KEY-----"),
    ];
    let extraction = run(&ruleset, &blocks);
    assert_eq!(extraction.mentions.len(), 1);
    assert_eq!(
        extraction.mentions[0].raw,
        "-----BEGIN PRIVATE KEY-----\tAAAA\n-----END PRIVATE KEY-----"
    );
    assert_eq!(extraction.mentions[0].parts.len(), 1);
    assert_eq!(extraction.mentions[0].parts[0].block_id, "blk_b");
    // 块文本以换行结尾时没有分隔符，原文一样。
    let blocks = [
        InputBlock::paragraph("blk_a", "-----BEGIN PRIVATE KEY-----\n"),
        InputBlock::paragraph("blk_b", "AAAA\n-----END PRIVATE KEY-----"),
    ];
    let extraction = run(&ruleset, &blocks);
    assert_eq!(extraction.mentions.len(), 1);
    assert_eq!(
        extraction.mentions[0].raw,
        "-----BEGIN PRIVATE KEY-----\n\tAAAA\n-----END PRIVATE KEY-----"
    );
    // 不同父块的块不拼接。
    let blocks = [
        InputBlock::paragraph("blk_p", ""),
        InputBlock::paragraph("blk_a", "-----BEGIN PRIVATE KEY-----").parent(0),
        InputBlock::paragraph("blk_b", "AAAA\n-----END PRIVATE KEY-----").parent(0),
        InputBlock::paragraph("blk_c", "AAAA\n-----END PRIVATE KEY-----"),
    ];
    let extraction = run(&ruleset, &blocks);
    assert_eq!(extraction.mentions.len(), 1, "blk_c 自己拼不出完整的块");
    assert_eq!(extraction.mentions[0].parts.len(), 1);
}

#[test]
fn ext_002_key_value_matcher_on_metadata_block() {
    let pack = test_pack(
        r#"
[[rules]]
id = "spring_password"
name = "spring_password"
category = "credential"
severity = "high"
produces = "credential"
[rules.matcher]
type = "key_value"
keys = ["password"]
key_pattern = "^[Ss]pring[.]datasource[.]"
[[rules]]
id = "author"
name = "author"
category = "identity"
severity = "low"
produces = "person"
[rules.matcher]
type = "key_value"
keys = ["author"]
[[rules]]
id = "api_key"
name = "api_key"
category = "credential"
severity = "high"
produces = "credential"
confidence = 0.8
[rules.matcher]
type = "key_value"
key_pattern = "^(?P<env>prod|test)[.]api[.]key$"
value_pattern = "(?P<v>[0-9a-f]{32})"
value_group = "v"
[[rules.attributes]]
name = "default_for"
group = "env"
[[rules.examples.positive]]
text = "prod.api.key = 9f2c4e7a1b3d5f60718293a4b5c6d7e8"
[[rules.examples.negative]]
text = "other = 9f2c4e7a1b3d5f60718293a4b5c6d7e8"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(
        report.errors.is_empty() && warnings_except_samples(&report).is_empty(),
        "{:?} {:?}",
        report.errors,
        report.warnings
    );
    let blocks = [
        InputBlock::key_value("blk_1", "spring.datasource.password", "  Admin@123  "),
        InputBlock::key_value("blk_2", "spring.datasource.username", "root"),
        InputBlock::key_value("blk_3", "other.password", "nope"),
        InputBlock::key_value(
            "blk_4",
            "Spring.Datasource.Url",
            "jdbc:mysql://192.0.2.5/db",
        ),
        InputBlock::metadata("blk_5", "author", "张三", 0),
        InputBlock::key_value("blk_6", "prod.api.key", "9f2c4e7a1b3d5f60718293a4b5c6d7e8"),
        InputBlock::key_value("blk_7", "prod.api.key", "not-a-key"),
        InputBlock::paragraph("blk_8", "spring.datasource.password = Admin@123"),
    ];
    let extraction = run(&ruleset, &blocks);
    let password = extraction
        .mentions
        .iter()
        .find(|mention| mention.rule == "example.test/spring_password")
        .expect("口令");
    assert_eq!(password.raw, "Admin@123", "缺省取整个块文本去掉首尾空白");
    assert_eq!(
        password.span,
        clairmap_contracts::common::Span { start: 2, end: 11 }
    );
    assert_eq!(password.block_id, "blk_1");
    assert_eq!(
        extraction
            .mentions
            .iter()
            .filter(|mention| mention.rule == "example.test/spring_password")
            .count(),
        1,
        "键对不上的块不算；段落块不是键值规则的对象"
    );
    let author = extraction
        .mentions
        .iter()
        .find(|mention| mention.rule == "example.test/author")
        .expect("作者");
    assert_eq!(author.entity_type, EntityType::Person);
    assert_eq!(author.raw, "张三");
    assert_eq!(author.block_id, "blk_5");
    let api_key = extraction
        .mentions
        .iter()
        .find(|mention| mention.rule == "example.test/api_key")
        .expect("API 密钥");
    assert_eq!(api_key.raw, "9f2c4e7a1b3d5f60718293a4b5c6d7e8");
    assert_eq!(
        attr(&api_key.attributes, "default_for"),
        Some("prod"),
        "属性取自键路径正则的捕获组"
    );
    assert!(near(api_key.confidence, 0.7));
    assert_eq!(
        extraction
            .mentions
            .iter()
            .filter(|mention| mention.rule == "example.test/api_key")
            .count(),
        1,
        "值正则对不上的不算"
    );
    assert_eq!(extraction.mentions.len(), 3);
}

#[test]
fn ext_012_key_blocks_bind_siblings() {
    let pack = test_pack(
        r#"
[[rules]]
id = "spring_url"
name = "spring_url"
category = "web"
severity = "medium"
produces = "connection_string"
[rules.matcher]
type = "key_value"
keys = ["url"]
value_pattern = "(?P<v>jdbc:[a-z]+://[^ \t]+)"
value_group = "v"
[[rules.bind_siblings]]
key = "username"
type = "account"
relation = "part_of"
[[rules.bind_siblings]]
key = "password"
type = "credential"
relation = "part_of"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(
        report.errors.is_empty() && warnings_except_samples(&report).is_empty(),
        "{:?} {:?}",
        report.errors,
        report.warnings
    );
    let blocks = [
        InputBlock::key_value(
            "blk_1",
            "spring.datasource.url",
            "jdbc:mysql://192.0.2.5/db",
        ),
        InputBlock::key_value("blk_2", "spring.datasource.username", "app_user"),
        InputBlock::key_value("blk_3", "spring.datasource.password", "Admin@123"),
        InputBlock::key_value("blk_4", "other.username", "someone"),
    ];
    let extraction = run(&ruleset, &blocks);
    let main = extraction
        .mentions
        .iter()
        .find(|mention| mention.rule == "example.test/spring_url" && mention.parent.is_none())
        .expect("主提及");
    assert_eq!(main.raw, "jdbc:mysql://192.0.2.5/db");
    let group = attr(&main.attributes, "bind_group")
        .expect("bind_group")
        .to_string();
    assert_eq!(group.len(), 32);
    assert_eq!(attr(&main.attributes, "bind_role"), Some("url"));
    let siblings: Vec<_> = extraction
        .mentions
        .iter()
        .filter(|mention| mention.parent.is_some())
        .collect();
    assert_eq!(
        siblings.len(),
        2,
        "同级的 username 与 password；other.username 的上级路径不同，不算"
    );
    for sibling in &siblings {
        assert_eq!(sibling.parent.as_deref(), Some(main.id.as_str()));
        assert_eq!(
            attr(&sibling.attributes, "bind_group"),
            Some(group.as_str())
        );
        assert_eq!(attr(&sibling.attributes, "nested_rel"), Some("part_of"));
    }
    let account = siblings
        .iter()
        .find(|sibling| sibling.entity_type == EntityType::Account)
        .expect("account");
    assert_eq!(account.raw, "app_user");
    assert_eq!(attr(&account.attributes, "bind_role"), Some("username"));
    let credential = siblings
        .iter()
        .find(|sibling| sibling.entity_type == EntityType::Credential)
        .expect("credential");
    assert_eq!(credential.raw, "Admin@123");
    assert_eq!(attr(&credential.attributes, "bind_role"), Some("password"));
}

#[test]
fn ext_001_key_mention_waits_for_worker_fingerprint() {
    // 密钥类型：规范值在会话结束时才算（指纹在 metadata 子块里，晚于原文块到达）。
    // 没有指纹时能从原文算的（PEM 证书的 DER 摘要）照算，算不了的私钥标记待 worker。
    let pem = "-----BEGIN RSA PRIVATE KEY-----\nMIIB\n-----END RSA PRIVATE KEY-----";
    let cert = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----";
    let fingerprint_blocks = |body: &'static str, name: &'static str, value: &'static str| {
        [
            InputBlock::paragraph("blk_pem", body),
            InputBlock::metadata("blk_fp", name, value, 0),
        ]
    };
    // 同一份文档里先有一条被丢掉的证书（指纹不合法），再有一条私钥：丢掉证书后私钥的规范值照样算出来。
    {
        let pack = test_pack(
            r#"
[[rules]]
id = "crt"
name = "crt"
category = "credential"
severity = "critical"
produces = "certificate"
max_len = 16384
[rules.matcher]
type = "regex"
pattern = "-----BEGIN CERTIFICATE-----[A-Za-z0-9+/= \t\r\n]+-----END CERTIFICATE-----"
[[rules]]
id = "pem"
name = "pem"
category = "credential"
severity = "critical"
produces = "private_key"
max_len = 16384
[rules.matcher]
type = "regex"
pattern = "-----BEGIN [A-Z ]*PRIVATE KEY-----[^-]*-----END [A-Z ]*PRIVATE KEY-----"
"#,
        );
        let (ruleset, report) = compile(&[pack]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let blocks = [
            InputBlock::paragraph("blk_cert", cert),
            InputBlock::metadata("blk_cert_fp", "certificate.sha256_fingerprint", "abc", 0),
            InputBlock::paragraph("blk_pem", pem),
            InputBlock::metadata(
                "blk_pem_fp",
                "private_key.public_key_fingerprint",
                "SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=",
                2,
            ),
        ];
        let extraction = run(&ruleset, &blocks);
        assert_eq!(extraction.mentions.len(), 1);
        assert_eq!(extraction.mentions[0].entity_type, EntityType::PrivateKey);
        assert_eq!(
            extraction.mentions[0].normalized.as_deref(),
            Some("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU")
        );
        assert_eq!(extraction.stats.dropped_invalid, 1);
        assert_eq!(extraction.stats.candidates, 2);
    }
    {
        let pack = test_pack(
            r#"
[[rules]]
id = "pem"
name = "pem"
category = "credential"
severity = "critical"
produces = "private_key"
max_len = 16384
[rules.matcher]
type = "regex"
pattern = "-----BEGIN [A-Z ]*PRIVATE KEY-----[^-]*-----END [A-Z ]*PRIVATE KEY-----"
"#,
        );
        let (ruleset, report) = compile(&[pack]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            issue(
                &report,
                clairmap_contracts::rule_cmd::PackIssueCode::RegexUnicodeClass
            ),
            None
        );
        // 没有指纹：提及照出，标记待 worker，没有规范值。
        let extraction = lines(&ruleset, &[pem]);
        assert_eq!(extraction.mentions.len(), 1);
        let key = &extraction.mentions[0];
        assert_eq!(key.entity_type, EntityType::PrivateKey);
        assert!(key.normalized.is_none());
        assert_eq!(key.canon_v, None);
        assert_eq!(attr(&key.attributes, "canon_pending"), Some("worker"));
        assert_eq!(extraction.stats.dropped_invalid, 0);
        // 指纹到了：规范值在会话结束时算出来（去掉 base64 补位）。
        let extraction = run(
            &ruleset,
            &fingerprint_blocks(
                pem,
                "private_key.public_key_fingerprint",
                "SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=",
            ),
        );
        assert_eq!(extraction.mentions.len(), 1);
        let key = &extraction.mentions[0];
        assert_eq!(
            key.normalized.as_deref(),
            Some("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU")
        );
        assert_eq!(
            key.canon_v,
            Some(clairmap_contracts::ontology::CANON_VERSION)
        );
        assert_eq!(attr(&key.attributes, "canon_pending"), None);
        assert_eq!(extraction.stats.dropped_invalid, 0);
        // 指纹不像指纹（不是 32 字节的摘要）：这条提及在会话结束时才被判不合法丢掉。
        let extraction = run(
            &ruleset,
            &fingerprint_blocks(pem, "private_key.public_key_fingerprint", "SHA256:abc"),
        );
        assert!(extraction.mentions.is_empty());
        assert_eq!(extraction.stats.dropped_invalid, 1);
        assert_eq!(
            extraction.stats.candidates, extraction.stats.dropped_invalid,
            "丢弃的也计进候选数"
        );
    }
    {
        // 证书：PEM 的 DER 摘要在会话结束时从原文算；worker 给了指纹时用指纹。
        let pack = test_pack(
            r#"
[[rules]]
id = "crt"
name = "crt"
category = "credential"
severity = "critical"
produces = "certificate"
max_len = 16384
[rules.matcher]
type = "regex"
pattern = "-----BEGIN CERTIFICATE-----(?P<body>[A-Za-z0-9+/= \t\r\n]+)-----END CERTIFICATE-----"
[[rules.nested]]
type = "credential"
group = "body"
relation = "part_of"
"#,
        );
        let (ruleset, report) = compile(&[pack]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let extraction = lines(&ruleset, &[cert]);
        assert_eq!(extraction.mentions.len(), 2, "证书与它的嵌套提及");
        let main = &extraction.mentions[0];
        let body = &extraction.mentions[1];
        assert_eq!(main.entity_type, EntityType::Certificate);
        assert_eq!(attr(&main.attributes, "canon_pending"), None);
        assert_eq!(
            main.normalized.as_deref(),
            Some("sha256:ccf72380a62a235fbf5474c2a85f6f68d0a1398f2dada1b19df37e10d4aea723")
        );
        assert_eq!(body.parent.as_deref(), Some(main.id.as_str()));
        let fingerprint = "ABCD0123456789ABCD0123456789ABCD0123456789ABCD0123456789ABCD1234";
        let extraction = run(
            &ruleset,
            &fingerprint_blocks(cert, "certificate.sha256_fingerprint", fingerprint),
        );
        assert_eq!(extraction.mentions.len(), 2);
        assert_eq!(
            extraction.mentions[0].normalized.as_deref(),
            Some("sha256:abcd0123456789abcd0123456789abcd0123456789abcd0123456789abcd1234")
        );
        // 指纹不像指纹：证书在会话结束时才被判不合法丢掉，它的嵌套提及跟着不留。
        let extraction = run(
            &ruleset,
            &fingerprint_blocks(cert, "certificate.sha256_fingerprint", "abc"),
        );
        assert!(extraction.mentions.is_empty());
        assert_eq!(extraction.stats.dropped_invalid, 2);
        assert_eq!(
            extraction.stats.candidates, extraction.stats.dropped_invalid,
            "丢弃的也计进候选数"
        );
    }
}

/// account 原文自带 `@系统`（裁决 V12）：`@` 之后是全局主机键时就是系统标识，原文写明的优先于近邻锚点；
/// 不是全局主机键（短主机名、localhost、带端口）时照近邻与文档内作用域。
#[test]
fn ext_012_account_system_written_in_the_value_wins_over_neighbours() {
    let pack = test_pack(
        r#"
[[rules]]
id = "ip"
name = "ip"
category = "network"
severity = "low"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
[[rules]]
id = "acct"
name = "acct"
category = "identity"
severity = "medium"
produces = "account"
[rules.matcher]
type = "regex"
pattern = "(?P<v>[a-z_]{3,16}@(?:[0-9A-Za-z.:_-]+|\\[[0-9A-Fa-f:]+\\]))"
value_group = "v"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let table = [
        InputBlock::paragraph("blk_table", "").kind(BlockKind::Table {
            rows: 4,
            columns: 2,
        }),
        InputBlock::cell("blk_r0c0", 0, 0, "192.0.2.5", 0),
        InputBlock::cell("blk_r0c1", 0, 1, "root@192.0.2.9", 0),
        InputBlock::cell("blk_r1c0", 1, 0, "192.0.2.5", 0),
        InputBlock::cell("blk_r1c1", 1, 1, "root@localhost", 0),
        InputBlock::cell("blk_r2c0", 2, 0, "192.0.2.5", 0),
        InputBlock::cell("blk_r2c1", 2, 1, "root@db.example:3306", 0),
        InputBlock::cell("blk_r3c0", 3, 0, "192.0.2.5", 0),
        InputBlock::cell("blk_r3c1", 3, 1, "root@db.example:65536", 0),
    ];
    let extraction = run(&ruleset, &table);
    let account = |raw: &str| {
        extraction
            .mentions
            .iter()
            .find(|mention| mention.raw == raw)
            .unwrap_or_else(|| panic!("{raw}"))
            .normalized
            .clone()
    };
    assert_eq!(
        account("root@192.0.2.9"),
        Some("root@192.0.2.9".to_string()),
        "同一行有别的 IP 时也用原文写明的"
    );
    assert_eq!(
        account("root@localhost"),
        Some("root@192.0.2.5".to_string()),
        "localhost 不是全局主机键：照近邻"
    );
    assert_eq!(
        account("root@db.example:3306"),
        Some("root@db.example:3306/tcp".to_string()),
        "已校验的显式服务优先于近邻"
    );
    assert!(
        account("root@db.example:65536")
            .is_some_and(|scope| scope.starts_with("?doc:") && scope.ends_with("#root"))
    );
    // 没有近邻时：FQDN 与 IPv6 照原文，其余文档内未知。
    let extraction = lines(
        &ruleset,
        &["admin@example.com", "root@[2001:db8::1]", "root@example"],
    );
    let account = |raw: &str| {
        extraction
            .mentions
            .iter()
            .find(|mention| mention.raw == raw)
            .unwrap_or_else(|| panic!("{raw}"))
            .normalized
            .clone()
    };
    assert_eq!(
        account("admin@example.com"),
        Some("admin@example.com".to_string())
    );
    assert_eq!(
        account("root@[2001:db8::1]"),
        Some("root@[2001:db8::1]".to_string())
    );
    assert_eq!(
        account("root@example"),
        Some("?doc:doc_test#root".to_string())
    );
    assert_eq!(extraction.stats.dropped_invalid, 0);
}

/// account 的系统标识与 web_path 的站点取自近邻（裁决 V9）：只有全局主机键与带已知主机的 service 能当系统标识；
/// 回环地址、裸端口不当系统标识，提及不因此丢掉，规范值是文档内未知。
#[test]
fn ext_012_account_and_web_path_scope_from_nearby_anchors() {
    let account_rule = r#"
[[rules]]
id = "acct"
name = "acct"
category = "identity"
severity = "medium"
produces = "account"
[rules.matcher]
type = "regex"
pattern = "(?P<v>[a-z_]{4,16})"
value_group = "v"
"#;
    let host_rule = |id: &str, produces: &str, pattern: &str| {
        format!(
            "[[rules]]\nid = \"{id}\"\nname = \"{id}\"\ncategory = \"network\"\nseverity = \"low\"\nproduces = \"{produces}\"\n[rules.matcher]\ntype = \"regex\"\npattern = \"{pattern}\"\n"
        )
    };
    fn row(cells: [&str; 2]) -> [InputBlock<'_>; 3] {
        [
            InputBlock::paragraph("blk_table", "").kind(BlockKind::Table {
                rows: 1,
                columns: 2,
            }),
            InputBlock::cell("blk_c0", 0, 0, cells[0], 0),
            InputBlock::cell("blk_c1", 0, 1, cells[1], 0),
        ]
    }
    let account = |extraction: &clairmap_rules::engine::Extraction| {
        extraction
            .mentions
            .iter()
            .find(|mention| mention.entity_type == EntityType::Account)
            .expect("account")
            .normalized
            .clone()
    };
    // 同一表行的 service（带已知主机）是系统标识。
    let pack = test_pack(&format!(
        "{}{}",
        host_rule(
            "svc",
            "service",
            "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}:[0-9]{2,5}"
        ),
        account_rule
    ));
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        account(&run(&ruleset, &row(["192.0.2.5:3306", "app_user"]))),
        Some("app_user@192.0.2.5:3306/tcp".to_string())
    );
    // 全局主机键的 IP 是系统标识；回环地址不是（文档内未知，提及照留）。
    let pack = test_pack(&format!(
        "{}{}",
        host_rule("ip", "ip", "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"),
        account_rule
    ));
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        account(&run(&ruleset, &row(["192.0.2.9", "root"]))),
        Some("root@192.0.2.9".to_string())
    );
    let extraction = run(&ruleset, &row(["127.0.0.1", "admin"]));
    assert_eq!(
        account(&extraction),
        Some("?doc:doc_test#admin".to_string())
    );
    assert_eq!(extraction.stats.dropped_invalid, 0);
    // 裸端口没有主机，不当系统标识。
    let pack = test_pack(&format!(
        "{}{}",
        host_rule("port", "service", "^[0-9]{1,5}$"),
        account_rule
    ));
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let extraction = run(&ruleset, &row(["8080", "guest"]));
    assert_eq!(
        account(&extraction),
        Some("?doc:doc_test#guest".to_string())
    );
    let port = extraction
        .mentions
        .iter()
        .find(|mention| mention.entity_type == EntityType::Service)
        .expect("裸端口");
    assert!(port.unbound);
    assert_eq!(port.normalized.as_deref(), Some("?doc:doc_test#8080/tcp"));
    // web_path 的站点取自同一行的 url；没有站点时是文档内未知。
    let pack = test_pack(&format!(
        "{}{}",
        host_rule("url", "url", "https?://[^ \t]+"),
        host_rule("path", "web_path", "/[a-z0-9/]+")
    ));
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let extraction = lines(
        &ruleset,
        &["https://example.com:8443/admin /api/v1", "/alone/path"],
    );
    let path = |raw: &str| {
        extraction
            .mentions
            .iter()
            .find(|mention| mention.raw == raw)
            .unwrap_or_else(|| panic!("{raw}"))
            .normalized
            .clone()
    };
    assert_eq!(
        path("/api/v1"),
        Some("example.com:8443#/api/v1".to_string())
    );
    assert_eq!(
        path("/alone/path"),
        Some("?doc:doc_test#/alone/path".to_string())
    );
    assert_eq!(
        path("https://example.com:8443/admin"),
        Some("https://example.com:8443/admin".to_string())
    );
}

/// 校验器（Luhn）拒绝不合法的卡号：丢弃并计 dropped_invalid。
#[test]
fn ext_002_validator_rejects_invalid_candidate() {
    let pack = test_pack(
        r#"
[[rules]]
id = "card"
name = "card"
category = "finance"
severity = "high"
produces = "bank_card"
max_len = 64
validators = ["luhn"]
[rules.matcher]
type = "regex"
pattern = "(?P<v>[0-9]{8,19})"
value_group = "v"
[[rules.examples.positive]]
text = "4111111111111111"
[[rules.examples.negative]]
text = "4111111111111112"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let extraction = lines(&ruleset, &["card 4111111111111112 and 4111111111111111"]);
    assert_eq!(extraction.mentions.len(), 1);
    assert_eq!(extraction.mentions[0].raw, "4111111111111111");
    assert_eq!(extraction.stats.dropped_invalid, 1);
    assert_eq!(extraction.stats.candidates, 2);
}

/// 熵值下限（`min_entropy`）：不到下限的候选丢弃并计 dropped_invalid；声明 partial 的规则与号码类的掩码值不查熵。
#[test]
fn ext_008_min_entropy_drops_low_entropy_and_skips_partial() {
    let pack = test_pack(
        r#"
[[rules]]
id = "tok"
name = "tok"
category = "credential"
severity = "high"
produces = "access_key"
min_entropy = 3.0
[rules.matcher]
type = "regex"
pattern = "tok_(?P<v>[0-9A-Za-z]{8,64})"
value_group = "v"
[[rules]]
id = "part"
name = "part"
category = "credential"
severity = "high"
produces = "access_key"
min_entropy = 3.0
[rules.matcher]
type = "regex"
pattern = "part_(?P<v>[0-9A-Za-z]{8,64})"
value_group = "v"
[[rules.attributes]]
name = "partial"
value = "true"
[[rules]]
id = "phone"
name = "phone"
category = "identity"
severity = "medium"
produces = "phone"
min_entropy = 3.9
[rules.matcher]
type = "regex"
pattern = "(?:^|[^0-9])(?P<v>1[3-9][0-9*]{9})(?:[^0-9]|$)"
value_group = "v"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(
        report.errors.is_empty() && warnings_except_samples(&report).is_empty(),
        "{:?} {:?}",
        report.errors,
        report.warnings
    );
    let extraction = lines(
        &ruleset,
        &[
            "tok_aaaaaaaaaaaa tok_Xq7Lm2Pz9Rt4Wb8K part_bbbbbbbbbbbb 手机 138****1234 备用 13912345678",
        ],
    );
    let mut raws: Vec<&str> = extraction
        .mentions
        .iter()
        .map(|mention| mention.raw.as_str())
        .collect();
    raws.sort_unstable();
    // 低熵的 tok_ 值与完整手机号（11 个字符的熵最多 log2(11) ≈ 3.46）被丢；partial 与掩码号不查
    assert_eq!(raws, ["138****1234", "Xq7Lm2Pz9Rt4Wb8K", "bbbbbbbbbbbb"]);
    assert_eq!(extraction.stats.dropped_invalid, 2);
    assert_eq!(extraction.stats.candidates, 5);
}

#[test]
fn ext_001_deadline_returns_timeout() {
    let pack = test_pack(IP_RULE);
    let (ruleset, _) = compile(&[pack]);
    // 时限已经过了：喂第一块就超时，整份不提交。
    let mut session = ruleset.begin(
        clairmap_rules::engine::DocInput {
            document_id: "doc_t".into(),
        },
        Budget {
            deadline: Some(Instant::now() - Duration::from_secs(1)),
            max_mentions: 100,
        },
    );
    assert_eq!(
        session.feed(&InputBlock::paragraph("blk_1", "192.0.2.1").block_input(0)),
        Err(ExtractError::Timeout)
    );
    assert!(session.finish() == Err(ExtractError::Timeout), "整份不提交");
    // 之后再来一块也是超时。
    let mut session = ruleset.begin(
        clairmap_rules::engine::DocInput {
            document_id: "doc_t".into(),
        },
        Budget {
            deadline: Some(Instant::now() - Duration::from_secs(1)),
            max_mentions: 100,
        },
    );
    assert_eq!(
        session.feed_external_ref(&clairmap_rules::engine::ExternalRefInput {
            kind: clairmap_contracts::ir::ExternalRefKind::Hyperlink,
            target: "https://example.invalid/",
            block_seq: None,
        }),
        Err(ExtractError::Timeout)
    );
    // 时限没到：照常完成。
    let extraction = run_budget(
        &ruleset,
        &[InputBlock::paragraph("blk_1", "192.0.2.1")],
        Budget {
            deadline: Some(Instant::now() + Duration::from_secs(10)),
            max_mentions: 100,
        },
    );
    assert_eq!(extraction.mentions.len(), 1);
}

#[test]
fn ext_001_max_mentions_truncates() {
    let pack = test_pack(IP_RULE);
    let (ruleset, _) = compile(&[pack]);
    let text = "192.0.2.1 192.0.2.2 192.0.2.3 192.0.2.4 192.0.2.5";
    let extraction = lines(&ruleset, &[text]);
    assert_eq!(extraction.mentions.len(), 5);
    assert!(!extraction.truncated);
    let extraction = run_budget(
        &ruleset,
        &[InputBlock::paragraph("blk_1", text)],
        Budget {
            deadline: None,
            max_mentions: 2,
        },
    );
    assert_eq!(extraction.mentions.len(), 2);
    assert!(extraction.truncated);
    assert_eq!(extraction.mentions[0].raw, "192.0.2.1");
    assert_eq!(extraction.mentions[1].raw, "192.0.2.2");
    assert_eq!(extraction.stats.blocks, 1);
    // 候选数按留下的计（后面的块不再处理）。
    assert_eq!(extraction.stats.candidates, 2);
}

#[test]
fn ext_012_ocr_confidence_multiplies_and_hidden_is_recorded() {
    let pack = test_pack(IP_RULE);
    let (ruleset, _) = compile(&[pack]);
    let blocks = [
        InputBlock::paragraph("blk_ocr", "192.0.2.1")
            .origin(TextOrigin::Ocr)
            .confidence(0.5),
        InputBlock::paragraph("blk_hidden", "192.0.2.2").kind(BlockKind::TableCell {
            row: 0,
            column: 0,
            row_span: 1,
            col_span: 1,
        }),
    ];
    let mut hidden = blocks.clone();
    hidden[1].hidden = Some(clairmap_contracts::ir::HiddenReason::Row);
    let extraction = run(&ruleset, &hidden);
    assert_eq!(extraction.mentions.len(), 2);
    assert!(near(extraction.mentions[0].confidence, 0.2), "0.4 × 0.5");
    assert_eq!(
        attr(&extraction.mentions[0].attributes, "origin"),
        Some("ocr")
    );
    assert_eq!(
        attr(&extraction.mentions[1].attributes, "hidden"),
        Some("row")
    );
    assert_eq!(attr(&extraction.mentions[1].attributes, "origin"), None);
}

#[test]
fn ext_002_tag_only_rules_produce_doc_tags() {
    let pack = test_pack(
        r#"
[[rules]]
id = "classify"
name = "classify"
category = "classification"
severity = "info"
tags = ["confidential", "customer-a"]
[rules.matcher]
type = "keywords"
terms = ["机密", "内部资料"]
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let extraction = lines(&ruleset, &["本文档为机密，机密资料请勿外传。"]);
    assert!(extraction.mentions.is_empty());
    assert_eq!(extraction.tags.len(), 2);
    let tags: Vec<&str> = {
        let mut tags = extraction
            .tags
            .iter()
            .map(|tag| tag.tag.as_str())
            .collect::<Vec<_>>();
        tags.sort_unstable();
        tags
    };
    assert_eq!(tags, ["confidential", "customer-a"]);
    assert!(
        extraction
            .tags
            .iter()
            .all(|tag| tag.rule == "example.test/classify" && tag.id.starts_with("dtg_"))
    );
    assert_eq!(
        extraction.tags[0].id,
        clairmap_rules::ids::doc_tag_id(
            "doc_test",
            "rule",
            "example.test/classify",
            &extraction.tags[0].tag
        )
    );
    // rule test 能看到只打标签的命中。
    let hits = ruleset.test_text("example.test", "机密");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].entity_type, None);
    assert_eq!(hits[0].raw, "机密");
    assert_eq!(hits[0].tags, ["confidential", "customer-a"]);
}

/// 没有门控的规则走多模式预筛（`RegexSet`，只筛不定位）：关键词规则照旧每块都跑；正则规则只信按它自己的
/// `max_len` 接好的文本上的预筛结果（边界在截断处成立与否取决于截断长度，按最长的拼接长度筛不一定够），
/// 跨块的匹配与不筛时一样。
#[test]
fn ext_002_ungated_prefilter_keeps_keyword_rules_and_each_rules_own_stitch() {
    let pack = test_pack(
        r#"
[[rules]]
id = "kw"
name = "kw"
category = "classification"
severity = "low"
produces = "product"
[rules.matcher]
type = "keywords"
terms = ["cd"]
[[rules]]
id = "short"
name = "short"
category = "credential"
severity = "low"
produces = "credential"
max_len = 4
[rules.matcher]
type = "regex"
pattern = "[a-z]{4}$"
[[rules]]
id = "medium"
name = "medium"
category = "credential"
severity = "low"
produces = "credential"
max_len = 8
[rules.matcher]
type = "regex"
pattern = "[a-z]{6}$"
[[rules]]
id = "too-long"
name = "too-long"
category = "credential"
severity = "low"
produces = "credential"
max_len = 4
[rules.matcher]
type = "regex"
pattern = "[a-z]{6}$"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        report.ungated_rules,
        [
            "example.test/kw",
            "example.test/medium",
            "example.test/short",
            "example.test/too-long"
        ],
        "三条正则都没有可用的字面量（关键词规则也没有），正则的走预筛"
    );
    // 两块在源文本里直接相接（没有分隔符）："ab" + "cdef"，下一块只有 4 个字节，拼接长度 4 与 8 接出来的一样。
    let blocks = [
        InputBlock::paragraph("blk_a", "ab").source_span(0, 2),
        InputBlock::paragraph("blk_b", "cdef").source_span(2, 6),
    ];
    let extraction = run(&ruleset, &blocks);
    let mut found: Vec<(&str, &str, &str)> = extraction
        .mentions
        .iter()
        .map(|mention| {
            (
                mention.rule.as_str(),
                mention.block_id.as_str(),
                mention.raw.as_str(),
            )
        })
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            ("example.test/kw", "blk_b", "cd"),
            ("example.test/medium", "blk_a", "ab\tcdef"),
            ("example.test/short", "blk_b", "cdef")
        ],
        "关键词规则每块都跑；接 8 个字节的规则跨块命中；只接 4 个字节的规则在 blk_a 上接成 \"abcdef\" 后，命中起点落进了下一块，留给 blk_b 自己；要 6 个字节的规则在 blk_a 上接成的 \"abcdef\" 超过它自己的 max_len，按超长丢弃"
    );
    for mention in &extraction.mentions {
        if mention.block_id == "blk_a" {
            assert_eq!(mention.parts.len(), 1);
            assert_eq!(mention.parts[0].block_id, "blk_b");
        }
    }
    assert_eq!(extraction.stats.candidates, 4);
    assert_eq!(extraction.stats.dropped_oversize, 1);
}

/// 编译全部内置包（与核心的加载路径一致：内置来源、无停用项）。
fn builtin_ruleset() -> clairmap_rules::engine::Ruleset {
    use clairmap_rules::builtin;
    use clairmap_rules::pack::{LoadLimits, PackOrigin, parse_pack};
    let packs: Vec<(clairmap_contracts::rulepack::RulePack, PackOrigin)> = builtin::packs()
        .iter()
        .map(|(file, text)| {
            let pack = parse_pack(text, &LoadLimits::BUILTIN)
                .unwrap_or_else(|issue| panic!("{file} 不能按契约解析：{issue:?}"));
            (pack, PackOrigin::Builtin)
        })
        .collect();
    let vocabulary: clairmap_contracts::dictionary::Vocabulary =
        toml::from_str(builtin::vocabulary()).expect("内置词表能按契约解析");
    let registry: clairmap_contracts::dictionary::PlatformRegistry =
        toml::from_str(builtin::registry()).expect("平台注册表能按契约解析");
    let dictionaries: Vec<clairmap_contracts::dictionary::Dictionary> = builtin::dictionaries()
        .iter()
        .map(|(file, text)| toml::from_str(text).unwrap_or_else(|error| panic!("{file}：{error}")))
        .collect();
    clairmap_rules::engine::compile(clairmap_rules::engine::RulesetInput {
        packs,
        disabled: &std::collections::BTreeSet::new(),
        dictionaries,
        registry: Some(registry),
        vocabulary: &vocabulary,
        limits_user: LoadLimits::USER,
    })
    .0
}

/// 日志形态的合成文本：每行约 300 字节、六成是十六进制，带 UUID 形态的请求 ID、时间戳与文档保留段的地址；
/// 每 28 行一块 `paragraph`（约 8 KiB，worker 的日志模式凑出来的样子）。值全部虚构。
fn hex_dense_log_blocks(target_bytes: usize) -> Vec<InputBlock<'static>> {
    let mut state: u64 = 0x5eed_5eed_2026_1207;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 24) as u32
    };
    let mut hex = move |digits: usize| -> String {
        (0..digits).map(|_| format!("{:x}", next() & 15)).collect()
    };
    let mut blocks = Vec::new();
    let mut bytes = 0;
    let mut seq = 0;
    while bytes < target_bytes {
        let mut text = String::new();
        for _ in 0..28 {
            let level = ["INFO", "WARNING", "ERROR", "DEBUG"][(next() % 4) as usize];
            let last = next() % 256;
            text.push_str(&format!(
                "2026-09-28 10:{:02}:{:02}.{} {} nova-api [req-{}-{}] 192.0.2.{}:{} {} {} instance {} image {} elapsed {}ms\n",
                next() % 60,
                next() % 60,
                hex(6),
                level,
                hex(8),
                hex(4),
                last,
                8000 + next() % 2000,
                hex(32),
                "/v2/servers/detail",
                hex(8),
                hex(8),
                10 + next() % 900,
            ));
        }
        bytes += text.len();
        let id = leak(&format!("blk_{seq:032x}"));
        blocks.push(InputBlock::paragraph(id, leak(&text)));
        seq += 1;
    }
    blocks
}

/// 日志形态的长块（约 8 KiB、大量十六进制与 UUID 形态的请求 ID）上抽取不能被预筛拖垮：256 KiB 这种文本要在预算内跑完。
/// 调试构建下的耗时只有粗略意义，预算放得很宽（正常不到十分之一），只挡得住成倍的回退；更细的回退靠
/// `cargo xtask bench-extract --corpus <日志目录>` 在真实形态的文本上量。曾经的多模式预筛（惰性 DFA）在这种文本上
/// 把 OpenStack 形态的日志拖慢到 2.5 倍。
// REQ: EXT-004
#[test]
fn ext_004_hex_dense_log_blocks_finish_within_budget() {
    let ruleset = builtin_ruleset();
    let blocks = hex_dense_log_blocks(1 << 18);
    let start = Instant::now();
    let budget = Budget {
        deadline: Some(start + Duration::from_secs(30)),
        max_mentions: u32::MAX,
    };
    let mut session = ruleset.begin(
        clairmap_rules::engine::DocInput {
            document_id: "doc_log".into(),
        },
        budget,
    );
    for (seq, block) in blocks.iter().enumerate() {
        session
            .feed(&block.block_input(seq as u32))
            .expect("日志形态的文本不该超时");
    }
    let extraction = session.finish().expect("日志形态的文本不该超时");
    eprintln!(
        "hex-dense 1 MiB: {:.2} s, {} candidates",
        start.elapsed().as_secs_f64(),
        extraction.stats.candidates
    );
    assert!(extraction.stats.bytes >= 1 << 18);
    assert!(extraction.stats.candidates > 100, "至少有地址与服务");
}

/// 抽取值组就是整条命中的规则只找整条命中、不解捕获组；带前缀的、要从捕获组取属性的不走这条捷径。
/// 几种写法抽出来的提及要一样（同类型同区间会去重，所以分别编译）。
#[test]
fn ext_002_whole_value_rules_match_like_capturing_rules() {
    let rule = |id: &str, pattern: &str, extra: &str| {
        format!(
            r#"
[[rules]]
id = "{id}"
name = "{id}"
category = "credential"
severity = "low"
produces = "credential"
[rules.matcher]
type = "regex"
pattern = "{pattern}"
{extra}"#
        )
    };
    let cases = [
        (
            "whole",
            rule("whole", "(?P<v>[a-z]{3}[0-9]{4})", ""),
            vec![(0, 7), (11, 18)],
        ),
        (
            "prefixed",
            rule(
                "prefixed",
                "id=(?P<v>[a-z]{3}[0-9]{4})",
                "value_group = \"v\"\n",
            ),
            vec![(11, 18)],
        ),
        (
            "attributed",
            rule(
                "attributed",
                "(?P<v>[a-z]{3}[0-9]{4})",
                "[[rules.attributes]]\nname = \"kind\"\ngroup = \"v\"\n",
            ),
            vec![(0, 7), (11, 18)],
        ),
    ];
    let text = "abc1234 id=xyz5678";
    for (id, pack, spans) in cases {
        let pack = test_pack(&pack);
        let (ruleset, report) = compile(&[pack]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let extraction = lines(&ruleset, &[text]);
        let found: Vec<(u32, u32)> = extraction
            .mentions
            .iter()
            .map(|mention| (mention.span.start, mention.span.end))
            .collect();
        assert_eq!(found, spans, "{id}");
        for mention in &extraction.mentions {
            let kind = attr(&mention.attributes, "kind");
            if id == "attributed" {
                assert_eq!(kind, Some(mention.raw.as_str()));
            } else {
                assert!(kind.is_none(), "{id}");
            }
        }
    }
}
