//! 规则命令的测试（EXT-005、SEC-012、LOG-003、LOG-004、PLT-011；ADR-0039 D96、D99）：
//! 检查、导入、启停、试规则与审计。经 `Engine::run_command` 执行；不需要 worker。

use std::collections::BTreeSet;

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::{ErrorCode, ErrorInfo};
use clairmap_contracts::common::Severity;
use clairmap_contracts::extract_cmd::ExtractTrigger;
use clairmap_contracts::ir::{BlockKind, Locator, ParserInfo, TextEncoding, TextOrigin};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rule_cmd::{
    PackIssueCode, PackOrigin, RuleCheckReport, RuleDetail, RuleImportResult, RuleList,
    RuleTestResult, RuleToggleResult,
};
use clairmap_contracts::system::{DoctorReport, FindingLevel};
use clairmap_contracts::worker::{AttemptResult, DoneStats};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;
use crate::Engine;
use crate::infra::jobs::{self, JobKind, TreeBudget};
use crate::infra::sandbox::AttemptOutcome;
use crate::infra::sandbox::validate::{AcceptedBlock, AcceptedHead, block_id, locator_jcs};
use crate::infra::sandbox::{StagedBlocks, StagedIr};
use crate::modules::audit::list_events;
use crate::modules::extract::{self, ExtractRequest, ExtractScope};
use crate::modules::ingest::test_support::write_tx;
use crate::modules::parse;
use crate::modules::project::ProjectSession;
use crate::runtime::test_support::Env;

// ---------------------------------------------------------------------------------------------
// 公共辅助
// ---------------------------------------------------------------------------------------------

struct Fixture {
    env: Env,
    engine: Engine,
}

impl Fixture {
    fn new() -> Self {
        let env = Env::new();
        let engine = env.engine();
        engine.run_command("init", Value::Null).expect("初始化成功");
        Self { env, engine }
    }

    fn session(&self) -> ProjectSession {
        let runtime = self.engine.runtime().expect("运行时");
        crate::modules::project::open_session_for_write_as(
            &runtime.project_env(),
            &runtime.default_project_id,
            AuditAction::RuleChange,
        )
        .expect("项目会话")
    }

    fn write(&self, name: &str, body: &str) -> String {
        let path = self.env.root().join(name);
        std::fs::create_dir_all(path.parent().expect("父目录")).expect("建目录");
        std::fs::write(&path, body).expect("写文件");
        path.display().to_string()
    }
}

fn ok<T: DeserializeOwned>(engine: &Engine, name: &str, params: Value) -> T {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|error| panic!("{name} 应成功：{error}"));
    assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
    serde_json::from_value(reply.data).expect("输出符合契约")
}

/// 带结果数据的失败（`rule.check` 的报告）或直接的命令错误，统一成错误信息。
fn failed(engine: &Engine, name: &str, params: Value) -> (ErrorInfo, Value) {
    match engine.run_command(name, params) {
        Ok(reply) => {
            let error = reply.error.expect("应有错误");
            (error, reply.data)
        }
        Err(error) => (error.info(), Value::Null),
    }
}

fn failure(engine: &Engine, name: &str, params: Value) -> CommandError {
    match engine.run_command(name, params) {
        Err(error) => error,
        Ok(reply) => panic!("{name} 应失败：{:?}", reply.error),
    }
}

/// 命令测试用的规则包（包 ID 用 `example.` 前缀）：规则都选内置五个包不覆盖的形态，规则 ID 由本测试控制；
/// 最后一条只打标签、抽不出字面量，用来验证 `rule check` 的 `ungated_rules` 提示。
const TEST_PACK: &str = r#"
format_version = 1
id = "example.a4-e2e"
name = "a4 命令测试规则"
version = "1.0.0"

[[rules]]
id = "bizsys"
name = "虚构的业务系统编号"
category = "system"
severity = "info"
produces = "business_system"
[rules.matcher]
type = "regex"
pattern = "ZTA4SYS-[0-9]{4}"
[[rules.examples.positive]]
text = "系统编号 ZTA4SYS-0001"
expect = "ZTA4SYS-0001"
[[rules.examples.negative]]
text = "没有编号"

[[rules]]
id = "devserial"
name = "虚构的设备序列号"
category = "device"
severity = "info"
produces = "device_serial"
[rules.matcher]
type = "regex"
pattern = "ZTA4DEV-[0-9A-Z]{6}"
[[rules.examples.positive]]
text = "设备 ZTA4DEV-A1B2C3"
expect = "ZTA4DEV-A1B2C3"
[[rules.examples.negative]]
text = "没有设备"

[[rules]]
id = "probe-ak"
name = "虚构前缀的访问密钥"
category = "credential"
severity = "high"
produces = "access_key"
[rules.matcher]
type = "regex"
pattern = "ZTA4AK-[0-9A-Z]{12}"
[[rules.examples.positive]]
text = "密钥 ZTA4AK-ABCD1234EFGH"
expect = "ZTA4AK-ABCD1234EFGH"
[[rules.examples.negative]]
text = "没有密钥"

[[rules]]
id = "punctuation"
name = "标点串（只打标签）"
category = "classification"
severity = "info"
tags = ["suspicious-text"]
[rules.matcher]
type = "regex"
pattern = "[^0-9A-Za-z \t]{6,}"
[[rules.examples.positive]]
text = "======"
[[rules.examples.negative]]
text = "普通文本"
"#;

/// 样例不过的包：正样例的文本命不中，导入照常、但停用。
const BAD_SAMPLE_PACK: &str = r#"
format_version = 1
id = "example.a4-bad-sample"
name = "样例失败的测试规则"
version = "1.0.0"

[[rules]]
id = "bizsys"
name = "虚构的业务系统编号"
category = "system"
severity = "info"
produces = "business_system"
[rules.matcher]
type = "regex"
pattern = "ZTA4SYS-[0-9]{4}"
[[rules.examples.positive]]
text = "这里没有编号"
expect = "ZTA4SYS-0001"
[[rules.examples.negative]]
text = "普通文本"
"#;

fn import_test_pack(fixture: &Fixture) -> RuleImportResult {
    let path = fixture.write("example.a4-e2e.rules.toml", TEST_PACK);
    ok(&fixture.engine, "rule.import", json!({ "path": path }))
}

// ---------------------------------------------------------------------------------------------
// 检查、导入、启停
// ---------------------------------------------------------------------------------------------

#[test]
fn ext_005_rule_import_check_enable_disable() {
    let fixture = Fixture::new();
    let path = fixture.write("example.a4-e2e.rules.toml", TEST_PACK);

    let report: RuleCheckReport = ok(&fixture.engine, "rule.check", json!({ "path": &path }));
    assert!(report.ok, "{:?}", report.errors);
    assert_eq!(report.pack_id.as_deref(), Some("example.a4-e2e"));
    assert_eq!(report.version.as_deref(), Some("1.0.0"));
    assert!(!report.signed, "测试包没有签名");
    assert!(report.errors.is_empty());
    assert_eq!(report.samples.failed.len(), 0);
    assert_eq!(report.samples.passed, 8, "四条规则各一条正样例与负样例");
    assert!(
        report
            .ungated_rules
            .iter()
            .any(|rule| rule == "example.a4-e2e/punctuation"),
        "抽不出字面量的规则列在 ungated_rules：{:?}",
        report.ungated_rules
    );

    let imported: RuleImportResult = ok(&fixture.engine, "rule.import", json!({ "path": &path }));
    assert_eq!(imported.pack.id, "example.a4-e2e");
    assert_eq!(imported.pack.origin, PackOrigin::Imported);
    assert!(!imported.pack.signed);
    assert!(imported.pack.enabled);
    assert_eq!(imported.pack.rules, 4);
    assert_eq!(imported.pack.enabled_rules, 4);
    assert_eq!(imported.replaced, None);
    assert!(imported.report.ok);

    let list: RuleList = ok(
        &fixture.engine,
        "rule.list",
        json!({ "pack": "example.a4-e2e", "rules": true }),
    );
    assert_eq!(list.packs.len(), 1);
    assert_eq!(list.packs[0].id, "example.a4-e2e");
    assert_eq!(list.packs[0].origin, PackOrigin::Imported);
    assert!(list.packs[0].enabled);
    assert_eq!(list.rules.len(), 4);
    assert!(list.rules.iter().all(|rule| rule.enabled));
    assert!(list.rules.iter().all(|rule| rule.samples == 2));

    let detail: RuleDetail = ok(
        &fixture.engine,
        "rule.show",
        json!({ "target": "example.a4-e2e/probe-ak" }),
    );
    assert_eq!(detail.pack.id, "example.a4-e2e");
    let rule = detail.rule.expect("规则的完整定义");
    assert_eq!(rule.id, "probe-ak");
    assert_eq!(rule.produces, Some(EntityType::AccessKey));
    assert_eq!(rule.severity, Severity::High);

    // 整包停用：导入包改自身的启用状态。
    let toggled: RuleToggleResult = ok(
        &fixture.engine,
        "rule.disable",
        json!({ "target": "example.a4-e2e" }),
    );
    assert_eq!((toggled.enabled, toggled.changed), (false, true));
    let list: RuleList = ok(
        &fixture.engine,
        "rule.list",
        json!({ "pack": "example.a4-e2e", "rules": true }),
    );
    assert!(!list.packs[0].enabled);
    assert_eq!(list.packs[0].enabled_rules, 0);
    assert!(list.rules.iter().all(|rule| !rule.enabled));
    let again: RuleToggleResult = ok(
        &fixture.engine,
        "rule.disable",
        json!({ "target": "example.a4-e2e" }),
    );
    assert_eq!((again.enabled, again.changed), (false, false));

    let toggled: RuleToggleResult = ok(
        &fixture.engine,
        "rule.enable",
        json!({ "target": "example.a4-e2e" }),
    );
    assert_eq!((toggled.enabled, toggled.changed), (true, true));

    // 单条规则停用：写启停覆盖，包本身仍启用。
    let toggled: RuleToggleResult = ok(
        &fixture.engine,
        "rule.disable",
        json!({ "target": "example.a4-e2e/devserial" }),
    );
    assert_eq!((toggled.enabled, toggled.changed), (false, true));
    let list: RuleList = ok(
        &fixture.engine,
        "rule.list",
        json!({ "pack": "example.a4-e2e", "rules": true }),
    );
    assert!(list.packs[0].enabled);
    assert_eq!(list.packs[0].enabled_rules, 3);
    let devserial = list
        .rules
        .iter()
        .find(|rule| rule.reference == "example.a4-e2e/devserial")
        .expect("设备序列号规则");
    assert!(!devserial.enabled);

    // 内置包也可以停用（写整包覆盖）。
    let toggled: RuleToggleResult = ok(
        &fixture.engine,
        "rule.disable",
        json!({ "target": "clairmap.network" }),
    );
    assert!(toggled.changed);
    let list: RuleList = ok(
        &fixture.engine,
        "rule.list",
        json!({ "pack": "clairmap.network" }),
    );
    assert_eq!(list.packs[0].origin, PackOrigin::Builtin);
    assert!(!list.packs[0].enabled);
    let _: RuleToggleResult = ok(
        &fixture.engine,
        "rule.enable",
        json!({ "target": "clairmap.network" }),
    );

    // 同 ID 覆盖：`replaced` 报旧版本。
    let replaced: RuleImportResult = ok(&fixture.engine, "rule.import", json!({ "path": &path }));
    assert_eq!(replaced.replaced.as_deref(), Some("1.0.0"));
    assert!(replaced.pack.enabled);

    // 不存在与写法不对的目标。
    let error = failure(
        &fixture.engine,
        "rule.show",
        json!({ "target": "example.a4-e2e/no-such-rule" }),
    );
    assert_eq!(error.code, ErrorCode::NotFound);
    let error = failure(&fixture.engine, "rule.enable", json!({ "target": "a/b/c" }));
    assert_eq!(error.code, ErrorCode::Usage);
}

#[test]
fn ext_005_rule_import_reserved_namespace_rejected() {
    let fixture = Fixture::new();
    const PACK: &str = r#"
format_version = 1
id = "clairmap.fake-a4"
name = "冒充官方的包"
version = "1.0.0"

[[rules]]
id = "ak"
name = "AWS AccessKey ID"
category = "credential"
severity = "high"
produces = "access_key"
[rules.matcher]
type = "regex"
pattern = "AKIA[0-9A-Z]{16}"
[[rules.examples.positive]]
text = "AKIAIOSFODNN7EXAMPLE"
expect = "AKIAIOSFODNN7EXAMPLE"
[[rules.examples.negative]]
text = "普通文本"
"#;
    let path = fixture.write("clairmap.fake-a4.rules.toml", PACK);

    let (info, data) = failed(&fixture.engine, "rule.check", json!({ "path": &path }));
    assert_eq!(info.code, ErrorCode::CheckFailed);
    let report: RuleCheckReport = serde_json::from_value(data).expect("检查报告");
    assert!(!report.ok);
    assert!(
        report
            .errors
            .iter()
            .any(|issue| issue.code == PackIssueCode::ReservedNamespace),
        "{:?}",
        report.errors
    );

    let error = failure(&fixture.engine, "rule.import", json!({ "path": &path }));
    assert_eq!(error.code, ErrorCode::Denied);
    assert!(
        !error.message.contains("AKIAIOSFODNN7EXAMPLE"),
        "错误信息不含包原文或样例：{}",
        error.message
    );
    let list: RuleList = ok(&fixture.engine, "rule.list", json!({}));
    assert!(
        !list.packs.iter().any(|pack| pack.id == "clairmap.fake-a4"),
        "没有写入"
    );
    // 按不存在的包过滤是 NOT_FOUND（给脚本一个明确的信号）。
    let error = failure(
        &fixture.engine,
        "rule.list",
        json!({ "pack": "clairmap.fake-a4" }),
    );
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[test]
fn ext_005_failing_samples_import_disabled_and_cannot_enable() {
    let fixture = Fixture::new();
    let path = fixture.write("example.a4-bad-sample.rules.toml", BAD_SAMPLE_PACK);

    let report: RuleCheckReport = ok(&fixture.engine, "rule.check", json!({ "path": &path }));
    assert!(report.ok, "样例失败不是加载错误：{:?}", report.errors);
    assert_eq!(report.samples.failed.len(), 1);
    assert!(report.samples.failed[0].positive);

    let imported: RuleImportResult = ok(&fixture.engine, "rule.import", json!({ "path": &path }));
    assert!(!imported.pack.enabled, "样例没有全过的包导入但停用");
    assert_eq!(imported.pack.enabled_rules, 0);
    assert_eq!(imported.report.samples.failed.len(), 1);

    let error = failure(
        &fixture.engine,
        "rule.enable",
        json!({ "target": "example.a4-bad-sample" }),
    );
    assert_eq!(error.code, ErrorCode::CheckFailed);
    assert!(
        error.message.contains("样例"),
        "说明不能启用的原因：{}",
        error.message
    );
    let list: RuleList = ok(
        &fixture.engine,
        "rule.list",
        json!({ "pack": "example.a4-bad-sample" }),
    );
    assert!(!list.packs[0].enabled);
    assert_eq!(list.packs[0].enabled_rules, 0);
}

// ---------------------------------------------------------------------------------------------
// 试规则
// ---------------------------------------------------------------------------------------------

#[test]
fn ext_005_rule_test_text_and_samples() {
    let fixture = Fixture::new();
    import_test_pack(&fixture);

    let result: RuleTestResult = ok(
        &fixture.engine,
        "rule.test",
        json!({ "target": "example.a4-e2e", "text": "系统编号 ZTA4SYS-0001，设备 ZTA4DEV-A1B2C3" }),
    );
    assert!(!result.masked);
    assert!(result.samples.is_none());
    assert!(
        result
            .hits
            .iter()
            .any(|hit| hit.rule == "example.a4-e2e/bizsys"
                && hit.entity_type == Some(EntityType::BusinessSystem)
                && hit.raw == "ZTA4SYS-0001"),
        "业务系统编号命中（共 {} 条）",
        result.hits.len()
    );
    assert!(
        result
            .hits
            .iter()
            .any(|hit| hit.entity_type == Some(EntityType::DeviceSerial))
    );

    // 只试一条规则：命中只来自它。
    let only: RuleTestResult = ok(
        &fixture.engine,
        "rule.test",
        json!({ "target": "example.a4-e2e/bizsys", "text": "系统编号 ZTA4SYS-0001，设备 ZTA4DEV-A1B2C3" }),
    );
    assert!(!only.hits.is_empty());
    assert!(
        only.hits
            .iter()
            .all(|hit| hit.rule == "example.a4-e2e/bizsys")
    );

    // 不给文本与文档：跑该包的样例，只有计数与失败位置。
    let samples: RuleTestResult = ok(
        &fixture.engine,
        "rule.test",
        json!({ "target": "example.a4-e2e" }),
    );
    let report = samples.samples.expect("样例结果");
    assert_eq!(report.passed, 8);
    assert!(report.failed.is_empty());
    assert!(samples.hits.is_empty());

    // 参数约束：文本至多 64 KiB；--text 与 --doc 互斥。
    let big = "a".repeat(64 * 1024 + 1);
    let error = failure(
        &fixture.engine,
        "rule.test",
        json!({ "target": "example.a4-e2e", "text": big }),
    );
    assert_eq!(error.code, ErrorCode::Usage);
    let error = failure(
        &fixture.engine,
        "rule.test",
        json!({ "target": "example.a4-e2e", "text": "x", "doc": "doc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" }),
    );
    assert_eq!(error.code, ErrorCode::Usage);
    // 文档不存在。
    let error = failure(
        &fixture.engine,
        "rule.test",
        json!({ "target": "example.a4-e2e", "doc": "doc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" }),
    );
    assert_eq!(error.code, ErrorCode::NotFound);
}

// ---------------------------------------------------------------------------------------------
// 审计与错误信息
// ---------------------------------------------------------------------------------------------

#[test]
fn log_003_rule_change_audited() {
    let fixture = Fixture::new();
    let before = list_events(&fixture.engine.runtime().expect("运行时").global)
        .expect("事件")
        .into_iter()
        .filter(|event| event.action == "rule_change")
        .count();
    import_test_pack(&fixture);
    let _: RuleToggleResult = ok(
        &fixture.engine,
        "rule.disable",
        json!({ "target": "example.a4-e2e" }),
    );
    let _: RuleToggleResult = ok(
        &fixture.engine,
        "rule.enable",
        json!({ "target": "example.a4-e2e" }),
    );
    // 状态没有变化也记一条（事件本身记录“有人执行过这次启停”）。
    let _: RuleToggleResult = ok(
        &fixture.engine,
        "rule.enable",
        json!({ "target": "example.a4-e2e" }),
    );
    let events: Vec<_> = list_events(&fixture.engine.runtime().expect("运行时").global)
        .expect("事件")
        .into_iter()
        .filter(|event| event.action == "rule_change")
        .collect();
    assert_eq!(events.len(), before + 4, "{events:?}");
    let import = &events[before];
    assert_eq!(import.outcome, "success");
    assert_eq!(import.via, "cli");
    assert_eq!(import.project_id, None, "全局链的事件没有项目");
    let detail = import.detail.as_ref().expect("导入的 detail");
    assert_eq!(detail["pack"], "example.a4-e2e");
    assert_eq!(detail["rules"], 4);
    assert_eq!(detail["signed"], false);
    assert_eq!(detail["enabled"], true);
    assert_eq!(detail["replaced"], false);
    let text = events
        .iter()
        .filter_map(|event| event.detail.as_ref())
        .map(|detail| serde_json::to_string(detail).unwrap_or_default())
        .collect::<String>();
    assert!(
        !text.contains("AKIAIOSFODNN7EXAMPLE") && !text.contains("security@example.test"),
        "审计事件不含规则原文与样例：{text}"
    );
}

#[test]
fn log_004_rule_and_extract_errors_carry_no_values() {
    let fixture = Fixture::new();
    const SECRET: &str = "AKIAIOSFODNN7EXAMPLE";
    // 正则写错的包，样例里带一个像密钥的值：检查失败的报告只有问题代码、规则 ID、字段与行号。
    const BROKEN: &str = r#"
format_version = 1
id = "example.a4-broken"
name = "写错的包"
version = "1.0.0"

[[rules]]
id = "ak"
name = "AWS AccessKey ID"
category = "credential"
severity = "high"
produces = "access_key"
[rules.matcher]
type = "regex"
pattern = "(?<"
[[rules.examples.positive]]
text = "AKIAIOSFODNN7EXAMPLE"
expect = "AKIAIOSFODNN7EXAMPLE"
"#;
    let path = fixture.write("example.a4-broken.rules.toml", BROKEN);
    let (info, data) = failed(&fixture.engine, "rule.check", json!({ "path": &path }));
    assert_eq!(info.code, ErrorCode::CheckFailed);
    assert!(!info.message.contains(SECRET), "{}", info.message);
    assert!(
        !info.hint.as_deref().unwrap_or_default().contains(SECRET),
        "{:?}",
        info.hint
    );
    let data_text = serde_json::to_string(&data).expect("序列化");
    assert!(
        !data_text.contains(SECRET),
        "报告里没有样例文本：{data_text}"
    );
    let error = failure(&fixture.engine, "rule.import", json!({ "path": &path }));
    assert_eq!(error.code, ErrorCode::CheckFailed);
    assert!(!error.message.contains(SECRET));

    // 保留前缀的包：错误只有固定文字。
    let path = fixture.write(
        "clairmap.fake.rules.toml",
        &BROKEN.replace("example.a4-broken", "clairmap.a4-fake"),
    );
    let error = failure(&fixture.engine, "rule.import", json!({ "path": &path }));
    assert_eq!(error.code, ErrorCode::Denied);
    assert!(!error.message.contains(SECRET));

    // 抽取的命令错误：给出的文档前缀不回显。
    let error = failure(
        &fixture.engine,
        "extract.run",
        json!({ "doc": format!("doc_{SECRET}") }),
    );
    assert_eq!(error.code, ErrorCode::NotFound);
    assert!(!error.message.contains(SECRET), "{}", error.message);
    assert!(
        !error.hint.as_deref().unwrap_or_default().contains(SECRET),
        "{:?}",
        error.hint
    );
    // `--text` 与 `--doc` 互斥：用法错误不回显文本。
    let error = failure(
        &fixture.engine,
        "rule.test",
        json!({ "target": "example.a4-e2e", "text": SECRET, "doc": "doc_x" }),
    );
    assert!(!error.message.contains(SECRET));
}

// ---------------------------------------------------------------------------------------------
// doctor
// ---------------------------------------------------------------------------------------------

const DOC_A: &str = "doc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PARSER_TAG: &str = "clairmap.text@1";

fn sha_of(document_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(document_id.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn blocks(document_id: &str, texts: &[&str]) -> Vec<AcceptedBlock> {
    texts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let locator = Locator {
                line_start: Some(index as u32 + 1),
                line_end: Some(index as u32 + 1),
                ..Locator::default()
            };
            AcceptedBlock {
                index: index as u32,
                id: block_id(&sha_of(document_id), PARSER_TAG, &locator_jcs(&locator), 0),
                parent: None,
                kind: BlockKind::Paragraph,
                text: text.to_string(),
                locator,
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            }
        })
        .collect()
}

fn commit_ir(session: &ProjectSession, document_id: &str, texts: &[&str]) {
    let blocks = blocks(document_id, texts);
    let mut ir = StagedIr {
        head: AcceptedHead {
            sha256: sha_of(document_id),
            size: 4096,
            detected: "text".to_string(),
            declared_extension: Some("txt".to_string()),
            extension_mismatch: false,
            encoding: Some(TextEncoding::Utf8),
            parser: ParserInfo {
                id: "clairmap.text".to_string(),
                version: "1".to_string(),
            },
        },
        quality: Vec::new(),
        stats: DoneStats {
            blocks: blocks.len() as u32,
            ..DoneStats::default()
        },
        blocks: StagedBlocks::Memory(blocks),
        children: Vec::new(),
        external_refs: Vec::new(),
    };
    write_tx(session, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, document_id, 0)?;
        let claimed = jobs::claim_next_excluding(
            tx,
            "op-parse-a4-doctor",
            &[JobKind::Parse],
            &BTreeSet::new(),
            &[],
        )?
        .expect("刚入队的解析任务");
        let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        parse::commit_staged(tx, &claimed, &outcome, &mut ir)
    });
}

/// 一个小规则包：只要包 ID 与一条带样例的规则，用来制造“未签名”的导入包。
fn tiny_pack(id: &str) -> String {
    format!(
        r#"
format_version = 1
id = "{id}"
name = "doctor 测试规则包"
version = "1.0.0"

[[rules]]
id = "ipv4"
name = "IPv4 地址"
category = "network"
severity = "info"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:[0-9]{{1,3}}[.]){{3}}[0-9]{{1,3}}(?-u:\\b)"
[[rules.examples.positive]]
text = "地址 192.0.2.1"
expect = "192.0.2.1"
[[rules.examples.negative]]
text = "没有地址"

[[rules]]
id = "email"
name = "邮箱"
category = "identity"
severity = "info"
produces = "email"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)[0-9A-Za-z._%+-]+@[0-9A-Za-z-]+(?:[.][0-9A-Za-z-]+)*[.][A-Za-z]{{2,}}(?-u:\\b)"
[[rules.examples.positive]]
text = "联系人 security@example.test"
expect = "security@example.test"
[[rules.examples.negative]]
text = "没有邮箱"
"#
    )
}

fn findings<'a>(
    report: &'a DoctorReport,
    code: &str,
) -> Vec<&'a clairmap_contracts::system::DoctorFinding> {
    report
        .findings
        .iter()
        .filter(|finding| finding.code == code)
        .collect()
}

#[test]
fn plt_011_doctor_reports_rule_pack_and_extract_items() {
    let fixture = Fixture::new();
    let a = fixture.write(
        "example.a4-doctor-a.rules.toml",
        &tiny_pack("example.a4-doctor-a"),
    );
    let b = fixture.write(
        "example.a4-doctor-b.rules.toml",
        &tiny_pack("example.a4-doctor-b"),
    );
    let _: RuleImportResult = ok(&fixture.engine, "rule.import", json!({ "path": a }));
    let _: RuleImportResult = ok(&fixture.engine, "rule.import", json!({ "path": b }));

    // 用两个包组成的规则集抽一次：文档状态记下当时的指纹。
    let session = fixture.session();
    commit_ir(&session, DOC_A, &["地址 192.0.2.55"]);
    drop(session);
    let runtime = fixture.engine.runtime().expect("运行时");
    let session = fixture.session();
    extract::run_extract(
        &session,
        &runtime.global,
        &ExtractRequest {
            trigger: ExtractTrigger::Manual,
            scope: ExtractScope::Queued,
            threads: 1,
            doc_timeout: std::time::Duration::from_secs(60),
            max_mentions: 1000,
            interrupt: None,
            yara_max_mb: 16,
            sandbox: None,
        },
        None,
    )
    .expect("抽取");
    drop(session);

    // 改坏 b 的 TOML：装配时整包跳过（只提醒，抽取照常）；a 仍启用但没有签名（提示）。
    extract::set_pack_source_for_test(&runtime.global, "example.a4-doctor-b", "这不是 TOML [")
        .expect("改坏规则包");

    let reply = fixture
        .engine
        .run_command("doctor", Value::Null)
        .expect("doctor 有报告");
    let report: DoctorReport = serde_json::from_value(reply.data.clone()).expect("自检报告");
    let invalid = findings(&report, crate::doctor::codes::RULE_PACK_INVALID);
    assert_eq!(invalid.len(), 1, "{:?}", report.findings);
    assert_eq!(invalid[0].level, FindingLevel::Warning);
    assert!(invalid[0].message.contains("example.a4-doctor-b"));
    let unsigned = findings(&report, crate::doctor::codes::RULE_PACK_UNSIGNED);
    assert_eq!(unsigned.len(), 1, "{:?}", report.findings);
    assert_eq!(unsigned[0].level, FindingLevel::Info);
    assert!(unsigned[0].message.contains("example.a4-doctor-a"));
    let stale = findings(&report, crate::doctor::codes::EXTRACT_STALE);
    assert_eq!(stale.len(), 1, "{:?}", report.findings);
    assert_eq!(stale[0].level, FindingLevel::Warning);

    // 项目库的 canon_v 比程序新：抽取不可用（错误）。
    let session = fixture.session();
    session
        .db
        .write(
            crate::infra::db::OpSpec::new(AuditAction::Extract, Via::Cli),
            |tx| {
                crate::infra::db::meta_set(
                    tx,
                    "canon_v",
                    &(clairmap_contracts::ontology::CANON_VERSION + 1).to_string(),
                )
            },
        )
        .expect("写版本");
    drop(session);
    let reply = fixture
        .engine
        .run_command("doctor", Value::Null)
        .expect("doctor 有报告");
    let report: DoctorReport = serde_json::from_value(reply.data).expect("自检报告");
    let newer = findings(&report, crate::doctor::codes::EXTRACT_META_NEWER);
    assert_eq!(newer.len(), 1, "{:?}", report.findings);
    assert_eq!(newer[0].level, FindingLevel::Error);
}
