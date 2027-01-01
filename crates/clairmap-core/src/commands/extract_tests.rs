//! 抽取、提及与规则命令里与抽取/提及、遮挡、处理链有关的测试（EXT-001、EXT-002、SEC-012、LOG-004、LOG-005；
//! ADR-0039 D93、D99）。经 `Engine::run_command` 执行；不需要 worker 的用例直接用暂存 IR 喂规则引擎，
//! 起真 worker 的端到端在 `crates/clairmap-cli/tests/extract_e2e.rs`（黑盒安装，避免污染同一测试进程里其余用例）。
//!

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::common::Span;
use clairmap_contracts::extract_cmd::{
    ExtractStatus, ExtractSummary, ExtractTrigger, ExtractUnavailable, MentionList,
};
use clairmap_contracts::ingest::{DocumentDetail, ImportReport};
use clairmap_contracts::ir::{BlockKind, Locator, ParserInfo, TextEncoding, TextOrigin};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rule_cmd::RuleImportResult;
use clairmap_contracts::worker::{AttemptResult, DoneStats};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;
use crate::Engine;
use crate::infra::jobs::{self, JobKind, TreeBudget};
use crate::infra::sandbox::AttemptOutcome;
use crate::infra::sandbox::validate::{AcceptedBlock, AcceptedHead, block_id, locator_jcs};
use crate::infra::sandbox::{StagedBlocks, StagedIr};
use crate::modules::extract::{self, ExtractRequest, ExtractScope, MENTION_MASK, run_extract};
use crate::modules::ingest::test_support::{seed_document, write_tx};
use crate::modules::parse;
use crate::modules::project::ProjectSession;
use crate::runtime::test_support::Env;

// ---------------------------------------------------------------------------------------------
// 公共辅助
// ---------------------------------------------------------------------------------------------

/// 一个已初始化的临时环境与引擎。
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

    /// 默认项目的写会话（抽取动作）。
    fn session(&self) -> ProjectSession {
        let runtime = self.engine.runtime().expect("运行时");
        crate::modules::project::open_session_for_write_as(
            &runtime.project_env(),
            &runtime.default_project_id,
            AuditAction::Extract,
        )
        .expect("项目会话")
    }

    fn root(&self) -> PathBuf {
        self.env.root()
    }

    fn write(&self, name: &str, body: &str) -> String {
        let path = self.root().join(name);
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

fn fail(engine: &Engine, name: &str, params: Value) -> CommandError {
    match engine.run_command(name, params) {
        Err(error) => error,
        Ok(reply) => panic!("{name} 应失败：{:?}", reply.data),
    }
}

/// 命令测试用的规则包：包 ID 用 `example.` 前缀。规则都选内置五个包不覆盖的形态：
/// 带 `ZTA4SYS-` / `ZTA4DEV-` 固定前缀的虚构编号与序列号，以及一个内置包不会产出的秘密值形态
/// （`ZTA4AK-`，与内置的 AKIA、LTAI 等前缀不会撞区间）；最后一条只打标签、抽不出字面量，
/// 用来验证 `rule check` 的 `ungated_rules` 提示。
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

fn import_test_pack(fixture: &Fixture) -> RuleImportResult {
    let path = fixture.write("example.a4-e2e.rules.toml", TEST_PACK);
    ok(&fixture.engine, "rule.import", json!({ "path": path }))
}

// ---------------------------------------------------------------------------------------------
// 暂存 IR
// ---------------------------------------------------------------------------------------------

const DOC_A: &str = "doc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PARSER_TAG: &str = "clairmap.text@1";
const PARSE_OP: &str = "op-parse-a4-test";

fn sha_of(document_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(document_id.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn block_in(document_id: &str, index: u32, text: &str) -> AcceptedBlock {
    let locator = Locator {
        line_start: Some(index + 1),
        line_end: Some(index + 1),
        source_span: Some(Span {
            start: 0,
            end: text.len() as u32,
        }),
        ..Locator::default()
    };
    AcceptedBlock {
        index,
        id: block_id(&sha_of(document_id), PARSER_TAG, &locator_jcs(&locator), 0),
        parent: None,
        kind: BlockKind::Paragraph,
        text: text.to_string(),
        locator,
        hidden: None,
        origin: TextOrigin::Native,
        confidence: None,
    }
}

fn blocks(document_id: &str, texts: &[&str]) -> Vec<AcceptedBlock> {
    texts
        .iter()
        .enumerate()
        .map(|(index, text)| block_in(document_id, index as u32, text))
        .collect()
}

/// 与解析的消费循环一样：同一个写事务里结束解析任务、把 IR 写进 `prs_*`（提交时排抽取任务）。
fn commit_ir(session: &ProjectSession, document_id: &str, generation: u32, texts: &[&str]) {
    let blocks = blocks(document_id, texts);
    let mut ir = StagedIr {
        head: AcceptedHead {
            markdown_tables: None,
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
        seed_document(tx, document_id)?;
        jobs::enqueue_once(tx, JobKind::Parse, document_id, generation)?;
        let claimed =
            jobs::claim_next_excluding(tx, PARSE_OP, &[JobKind::Parse], &BTreeSet::new(), &[])?
                .expect("刚入队的解析任务");
        let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        parse::commit_staged(tx, &claimed, &outcome, &mut ir)
    });
}

fn request(scope: ExtractScope) -> ExtractRequest {
    ExtractRequest {
        trigger: ExtractTrigger::Manual,
        scope,
        threads: 1,
        doc_timeout: Duration::from_secs(60),
        max_mentions: 200_000,
        interrupt: None,
        yara_max_mb: 16,
        sandbox: None,
    }
}

/// 直接用 `run_extract`（真规则集，不经假后端）消费队列。
fn extract_direct(fixture: &Fixture, scope: ExtractScope) -> ExtractSummary {
    let runtime = fixture.engine.runtime().expect("运行时");
    let session = fixture.session();
    run_extract(&session, &runtime.global, &request(scope), None).expect("抽取")
}

/// `doc show` 的处理链用例导入的资料（只导入、不解析）。
const E2E_TEXT: &str = "客户资料摘录\n\
    文档保留段地址：192.0.2.10 与 198.51.100.7\n\
    联系人：security@example.test\n\
    示例访问密钥：AKIAIOSFODNN7EXAMPLE\n";

/// 测试包里带虚构前缀的访问密钥（与内置包的前缀不会撞区间）；`rule test` 的遮挡断言用它。
const TEST_AK: &str = "ZTA4AK-ABCD1234EFGH";
const BIZ_A: &str = "ZTA4SYS-0001";
const BIZ_B: &str = "ZTA4SYS-0002";

// ---------------------------------------------------------------------------------------------
// 真规则集但不经 worker：暂存 IR
// ---------------------------------------------------------------------------------------------

#[test]
fn ext_002_real_ruleset_smoke() {
    let fixture = Fixture::new();
    let imported = import_test_pack(&fixture);
    assert!(imported.pack.enabled, "{:?}", imported.report.samples);
    let session = fixture.session();
    commit_ir(
        &session,
        DOC_A,
        0,
        &[&format!("地址 192.0.2.55，系统编号 {BIZ_A}")],
    );
    drop(session);

    // 用真的规则集（`run_extract`，不是假后端）消费解析提交时排下的抽取任务：内置包与导入的包一起参与。
    let summary = extract_direct(&fixture, ExtractScope::Queued);
    assert_eq!(summary.unavailable, None);
    assert_eq!(summary.documents, 1);
    assert!(summary.mentions_new >= 2, "{summary:?}");

    // 内置网络包产出的 IP：只断言类型与包前缀（内置规则 ID 可能调整）。
    let ips: MentionList = ok(
        &fixture.engine,
        "mention.list",
        json!({ "entity_type": "ip", "limit": 100 }),
    );
    assert!(!ips.items.is_empty());
    assert!(
        ips.items.iter().all(|row| row
            .rule
            .as_deref()
            .is_some_and(|rule| rule.starts_with("clairmap.network/"))),
        "{:?}",
        ips.items
            .iter()
            .map(|row| row.rule.clone())
            .collect::<Vec<_>>()
    );
    // 导入的测试包确实参与了抽取：虚构编号由它产出。
    let biz: MentionList = ok(
        &fixture.engine,
        "mention.list",
        json!({ "entity_type": "business_system", "limit": 100 }),
    );
    assert_eq!(biz.items.len(), 1, "一条业务系统编号");
    assert_eq!(biz.items[0].raw, BIZ_A);
    assert!(
        biz.items[0]
            .rule
            .as_deref()
            .is_some_and(|rule| rule.starts_with("example.a4-e2e/")),
        "命中来自导入的规则包"
    );

    // 提交新一代 IR：旧地址与旧编号的提及退役，新的新增。
    let session = fixture.session();
    commit_ir(
        &session,
        DOC_A,
        1,
        &[&format!("地址 203.0.113.9，系统编号 {BIZ_B}")],
    );
    drop(session);
    let again = extract_direct(&fixture, ExtractScope::Queued);
    assert_eq!(again.documents, 1);
    assert!(again.mentions_new >= 1, "{again:?}");
    assert!(again.mentions_retired >= 1, "{again:?}");
    let biz: MentionList = ok(
        &fixture.engine,
        "mention.list",
        json!({ "entity_type": "business_system", "limit": 100 }),
    );
    assert_eq!(biz.items.len(), 1);
    assert_eq!(biz.items[0].raw, BIZ_B);
}

// ---------------------------------------------------------------------------------------------
// 遮挡（SEC-012）
// ---------------------------------------------------------------------------------------------

const SECRET_AK: &str = "AKIA0123456789ABCDEF";
const SECRET_IP: &str = "198.51.100.7";

/// 直接写两条提及（不经解析与规则引擎）：一条秘密类型、一条普通类型。
fn insert_mentions(fixture: &Fixture) {
    let session = fixture.session();
    session
        .db
        .write(
            crate::infra::db::OpSpec::new(AuditAction::Extract, Via::Cli),
            |tx| -> Result<(), crate::infra::db::SqlError> {
                seed_document(tx, DOC_A)?;
                extract::probe_mentions(
                    tx,
                    DOC_A,
                    &[
                        extract::ProbeMention {
                            id: "men_00000000000000000000000000000011",
                            block_id: "blk_00000000000000000000000000000001",
                            span: Span { start: 0, end: 10 },
                            entity_type: EntityType::AccessKey,
                            raw: SECRET_AK,
                            normalized: SECRET_AK,
                        },
                        extract::ProbeMention {
                            id: "men_00000000000000000000000000000012",
                            block_id: "blk_00000000000000000000000000000001",
                            span: Span { start: 20, end: 30 },
                            entity_type: EntityType::Ip,
                            raw: SECRET_IP,
                            normalized: SECRET_IP,
                        },
                    ],
                )
            },
        )
        .expect("写提及");
}

fn mention_rows(fixture: &Fixture, params: Value) -> MentionList {
    ok(&fixture.engine, "mention.list", params)
}

#[test]
fn sec_012_default_shows_plaintext() {
    let fixture = Fixture::new();
    insert_mentions(&fixture);
    let listed = mention_rows(&fixture, json!({ "limit": 50 }));
    assert!(!listed.masked, "缺省不遮挡");
    let secret = listed
        .items
        .iter()
        .find(|row| row.entity_type == EntityType::AccessKey)
        .expect("密钥提及");
    assert_eq!(secret.raw, SECRET_AK);
    assert_eq!(secret.normalized.as_deref(), Some(SECRET_AK));
    let detail: clairmap_contracts::extract_cmd::MentionDetail =
        ok(&fixture.engine, "mention.show", json!({ "id": secret.id }));
    assert!(!detail.masked);
    assert_eq!(detail.mention.raw, SECRET_AK);
}

#[test]
fn sec_012_mask_mode_hides_secret_values_in_mention_output() {
    let fixture = Fixture::new();
    insert_mentions(&fixture);
    let changed: clairmap_contracts::config_cmd::ConfigChangeResult = ok(
        &fixture.engine,
        "config.set",
        json!({ "key": "display.mask_secrets", "value": "true" }),
    );
    assert!(changed.changed);
    assert_eq!(changed.entry.value, Value::Bool(true));

    let listed = mention_rows(&fixture, json!({ "limit": 50 }));
    assert!(listed.masked);
    for row in &listed.items {
        if row.entity_type.is_secret() {
            assert_eq!(row.raw, MENTION_MASK, "秘密类型的原文整值遮挡");
            if row.normalized.is_some() {
                assert_eq!(row.normalized.as_deref(), Some(MENTION_MASK));
            }
        } else {
            assert_eq!(
                row.raw, MENTION_MASK,
                "夹具只有提及，没有同代 IR 与抽取覆盖证明"
            );
        }
    }
    let text = serde_json::to_string(&listed).expect("序列化");
    assert!(!text.contains(SECRET_AK), "遮挡后的输出里没有原值");

    let secret = listed
        .items
        .iter()
        .find(|row| row.entity_type == EntityType::AccessKey)
        .expect("密钥提及");
    let detail: clairmap_contracts::extract_cmd::MentionDisplayV1 =
        ok(&fixture.engine, "mention.show", json!({ "id": secret.id }));
    assert!(detail.masked);
    assert_eq!(detail.mention.raw, MENTION_MASK);
    assert_eq!(
        detail.mention.normalized.as_deref(),
        Some(MENTION_MASK),
        "规范值同样遮挡"
    );
    assert!(detail.mention.span.is_none());
    let text = serde_json::to_string(&detail).expect("序列化");
    assert!(!text.contains(SECRET_AK), "遮挡后的输出里没有原值");

    // `rule test` 的命中同样按遮挡模式处理（秘密类型的原文与规范值）。
    import_test_pack(&fixture);
    let result: clairmap_contracts::rule_cmd::RuleTestDisplayV1 = ok(
        &fixture.engine,
        "rule.test",
        json!({ "target": "example.a4-e2e", "text": format!("密钥 {TEST_AK}") }),
    );
    assert!(result.masked);
    let hit = result
        .hits
        .iter()
        .find(|hit| hit.entity_type == Some(EntityType::AccessKey))
        .expect("密钥命中");
    assert_eq!(hit.raw, MENTION_MASK);
    let text = serde_json::to_string(&result).expect("序列化");
    assert!(!text.contains(TEST_AK), "遮挡后的输出里没有原值");
}

// ---------------------------------------------------------------------------------------------
// 状态、处理链与错误信息
// ---------------------------------------------------------------------------------------------

#[test]
fn ext_002_extract_status_reuses_unchanged_rules() {
    let fixture = Fixture::new();
    import_test_pack(&fixture);
    let first: ExtractStatus = ok(&fixture.engine, "extract.status", json!({}));
    let assemblies = extract::assembly_count();
    let second: ExtractStatus = ok(&fixture.engine, "extract.status", json!({}));
    assert!(first == second, "同样的规则和资料应返回同样的状态");
    assert_eq!(
        extract::assembly_count() - assemblies,
        0,
        "规则输入未变，重复读取重新装配了规则集"
    );
}

#[test]
fn ext_002_extract_status_counts_and_stale_documents() {
    let fixture = Fixture::new();
    import_test_pack(&fixture);
    let session = fixture.session();
    commit_ir(&session, DOC_A, 0, &["地址 192.0.2.55"]);
    drop(session);
    let summary = extract_direct(&fixture, ExtractScope::Queued);
    assert_eq!(summary.documents, 1);

    let status: ExtractStatus = ok(&fixture.engine, "extract.status", json!({}));
    assert_eq!(status.documents_extracted, 1);
    assert_eq!(status.documents_stale, 0);
    assert_eq!(
        status
            .mentions
            .iter()
            .find(|item| item.entity_type == EntityType::Ip)
            .map(|item| item.count),
        Some(1)
    );
    assert_eq!(status.ruleset.len(), 64);
    assert_eq!(status.canon_v, clairmap_contracts::ontology::CANON_VERSION);
    assert_eq!(status.db_canon_v, Some(status.canon_v));

    // 停用一个规则包：规则集指纹变了，文档按旧指纹抽取。`--stale` 只重抽这些文档。
    let _: clairmap_contracts::rule_cmd::RuleToggleResult = ok(
        &fixture.engine,
        "rule.disable",
        json!({ "target": "example.a4-e2e" }),
    );
    let status: ExtractStatus = ok(&fixture.engine, "extract.status", json!({}));
    assert_eq!(status.documents_stale, 1);
    // REQ: PLT-019
    let pipeline: clairmap_contracts::pipeline::PipelineStatus =
        ok(&fixture.engine, "pipeline.status", json!({}));
    assert!(pipeline.segments[1].waiting.iter().any(|wait|
        wait.condition == clairmap_contracts::pipeline::WaitCondition::RulesChanged));
    let _: clairmap_contracts::pipeline::PipelineRun = ok(
        &fixture.engine,
        "pipeline.run",
        json!({"segment":["extract","graph"]}),
    );

    let summary: ExtractSummary = ok(&fixture.engine, "extract.run", json!({ "stale": true }));
    assert_eq!(summary.documents, 1);
    let status: ExtractStatus = ok(&fixture.engine, "extract.status", json!({}));
    assert_eq!(status.documents_stale, 0);

    // 互斥的范围参数在命令层拒绝。
    let error = fail(
        &fixture.engine,
        "extract.run",
        json!({ "all": true, "stale": true }),
    );
    assert_eq!(error.code, ErrorCode::Usage);
}

#[test]
fn sec_012_doc_content_uses_covered_ranges_and_omits_source_coordinates_across_pages() {
    use crate::display::MASK;

    let fixture = Fixture::new();
    import_test_pack(&fixture);
    let clip = format!("前缀 {TEST_AK} 后缀");
    let path = fixture.write("资料/遮挡.txt", &clip);
    let report: ImportReport = ok(
        &fixture.engine,
        "import",
        json!({ "paths": [path], "no_parse": true }),
    );
    let document = report.items[0].document_id.as_deref().expect("文档 ID");
    let session = fixture.session();
    commit_ir(&session, document, 0, &[&clip, "公开一行"]);
    let show = |mask, offset| -> Value {
        ok(
            &fixture.engine,
            "doc.show",
            json!({
                "document": document, "content": true, "mask": mask, "limit": 1, "offset": offset,
            }),
        )
    };
    fixture.engine.take_notices();
    let plain = show(false, 0);
    let original = &plain["content"]["blocks"][0];
    assert_eq!(original["text"], clip);
    assert_eq!(original["locator"]["source_span"]["end"], clip.len());
    let uncovered = show(true, 0);
    let covered_later = &uncovered["content"]["blocks"][0];
    assert_eq!(covered_later["text"], MASK);
    assert!(covered_later["locator"].get("source_span").is_none());
    assert!(
        fixture
            .engine
            .take_notices()
            .iter()
            .any(|notice| notice.contains("无法核对"))
    );

    let extracted = extract_direct(&fixture, ExtractScope::Queued);
    assert_eq!(extracted.done, 1);
    let masked = show(true, 0);
    let projected = &masked["content"]["blocks"][0];
    assert_eq!(projected["text"], format!("前缀 {MASK} 后缀"));
    assert_eq!(projected["id"], original["id"]);
    assert_eq!(projected["locator"]["line_start"], 1);
    assert!(projected["locator"].get("source_span").is_none());
    assert!(!masked.to_string().contains(TEST_AK));
    let next = show(true, 1);
    assert_eq!(next["content"]["page"]["total"], 2);
    assert_eq!(next["content"]["blocks"][0]["text"], "公开一行");
    assert!(
        next["content"]["blocks"][0]["locator"]
            .get("source_span")
            .is_none()
    );
}

// 只在带标记的区间产出凭据，重复出现的位置留给遮挡投影处理。
const MASK_BY_VALUE_PACK: &str = r#"
format_version = 1
id = "example.mask-by-value"
name = "逐字遮挡测试规则"
version = "1.0.0"

[[rules]]
id = "marked-value"
name = "带标记的虚构凭据"
category = "credential"
severity = "high"
produces = "credential"
[rules.matcher]
type = "regex"
pattern = "演练码<<(?P<value>[A-Za-z0-9]{1,20})>>"
value_group = "value"
[[rules.examples.positive]]
text = "演练码<<Zp8t>>"
expect = "Zp8t"
[[rules.examples.negative]]
text = "没有标记 Zp8t"
"#;

fn mask_by_value_document(fixture: &Fixture, texts: &[&str]) -> String {
    let pack = fixture.write("mask-by-value.rules.toml", MASK_BY_VALUE_PACK);
    let _: RuleImportResult = ok(&fixture.engine, "rule.import", json!({"path": pack}));
    let path = fixture.write("遮挡.txt", "用于暂存解析结果的测试资料");
    let report: ImportReport = ok(
        &fixture.engine,
        "import",
        json!({"paths": [path], "no_parse": true}),
    );
    let document = report.items[0].document_id.clone().expect("文档 ID");
    commit_ir(&fixture.session(), &document, 0, texts);
    assert_eq!(extract_direct(fixture, ExtractScope::Queued).done, 1);
    document
}

fn masked_block(fixture: &Fixture, document: &str, offset: u32) -> String {
    let detail: DocumentDetail = ok(
        &fixture.engine,
        "doc.show",
        json!({"document": document, "content": true, "mask": true, "limit": 1, "offset": offset}),
    );
    detail.content.expect("正文").blocks.remove(0).text
}

#[test]
fn sec_012_mask_by_value_repeated_in_same_block() {
    let fixture = Fixture::new();
    let document = mask_by_value_document(&fixture, &["演练码<<Zp8t>>，核对 Zp8t"]);
    assert!(
        masked_block(&fixture, &document, 0)
            == format!("演练码<<{MENTION_MASK}>>，核对 {MENTION_MASK}"),
        "同段的两个值都应遮挡"
    );
}

#[test]
fn sec_012_mask_by_value_repeated_in_another_block() {
    let fixture = Fixture::new();
    let document = mask_by_value_document(&fixture, &["Zp8t", "演练码<<Zp8t>>"]);
    assert!(
        masked_block(&fixture, &document, 0) == MENTION_MASK,
        "遮挡这一页时仍应使用后一页发现的值"
    );
    commit_ir(&fixture.session(), DOC_A, 0, &["Zp8t"]);
    assert_eq!(extract_direct(&fixture, ExtractScope::Queued).done, 1);
    assert!(
        masked_block(&fixture, DOC_A, 0) == "Zp8t",
        "逐字匹配只用本文档的值"
    );
}

#[test]
fn sec_012_mask_by_value_embedded_in_a_larger_string() {
    let fixture = Fixture::new();
    let document = mask_by_value_document(
        &fixture,
        &["演练码<<Zp8t>>，演练码<<Q9Q9>>", "a9Zp8t7b zP8t Q9Q9Q9"],
    );
    assert!(
        masked_block(&fixture, &document, 1) == format!("a9{MENTION_MASK}7b zP8t {MENTION_MASK}"),
        "紧邻字母数字仍遮挡，匹配区间可重叠，只有大小写相同才匹配"
    );
}

#[test]
fn sec_012_mask_by_value_account_equal_to_credential() {
    let fixture = Fixture::new();
    let document = mask_by_value_document(&fixture, &["默认账号 Zp8t/Zp8t"]);
    assert!(
        masked_block(&fixture, &document, 0) == format!("默认账号 {MENTION_MASK}/{MENTION_MASK}"),
        "账号与凭据两处都应遮挡"
    );
}

#[test]
fn sec_012_mask_by_value_mention_list_and_show() {
    let fixture = Fixture::new();
    let document = mask_by_value_document(&fixture, &["默认账号 Zp8t/Zp8t"]);
    let listed = mention_rows(&fixture, json!({"doc": document, "mask": true}));
    let account = listed
        .items
        .iter()
        .find(|row| row.entity_type == EntityType::Account)
        .expect("未按类型过滤的列表里有账号");
    let detail: clairmap_contracts::extract_cmd::MentionDisplayV1 = ok(
        &fixture.engine,
        "mention.show",
        json!({"id": account.id, "mask": true}),
    );
    for item in [account, &detail.mention] {
        assert!(item.raw == MENTION_MASK, "与凭据同值的账号应遮挡");
        assert!(
            item.normalized
                .as_deref()
                .is_none_or(|value| value == MENTION_MASK),
            "规范值不能泄露同一个凭据"
        );
    }
}

#[test]
fn sec_012_mask_by_value_short_repeat_warns() {
    let fixture = Fixture::new();
    let document = mask_by_value_document(&fixture, &["演练码<<Z8t>>", "编号 AZ8t9"]);
    fixture.engine.take_notices();
    assert!(masked_block(&fixture, &document, 0) == format!("演练码<<{MENTION_MASK}>>"));
    assert!(
        fixture.engine.take_notices().is_empty(),
        "提及本身可完整遮挡"
    );
    assert!(masked_block(&fixture, &document, 1) == "编号 AZ8t9");
    assert!(
        fixture
            .engine
            .take_notices()
            .iter()
            .any(|notice| notice.contains("部分内容无法核对") && notice.contains("短秘密值")),
        "出现未扩展遮挡的短值时要提示"
    );
}

#[test]
fn log_005_doc_show_lists_extract_attempts() {
    let fixture = Fixture::new();
    let path = fixture.write("资料/摘录.txt", E2E_TEXT);
    let report: ImportReport = ok(
        &fixture.engine,
        "import",
        json!({ "paths": [path], "no_parse": true }),
    );
    let document = report.items[0].document_id.clone().expect("文档 ID");
    // 用生产路径提交一份 IR（解析任务在同一事务里结束，抽取任务随之入队）。
    let session = fixture.session();
    commit_ir(&session, &document, 0, &["地址 192.0.2.55"]);
    drop(session);
    let _: ExtractSummary = ok(&fixture.engine, "extract.run", json!({}));

    let detail: DocumentDetail = ok(
        &fixture.engine,
        "doc.show",
        json!({ "document": &document }),
    );
    let extraction = detail.extraction.expect("抽取一节");
    assert_eq!(extraction.state.as_deref(), Some("done"));
    assert_eq!(extraction.ruleset.as_ref().map(String::len), Some(64));
    assert_eq!(
        extraction
            .mentions
            .iter()
            .find(|item| item.entity_type == EntityType::Ip)
            .map(|item| item.count),
        Some(1)
    );
    let chain = detail.chain.expect("处理链");
    use clairmap_contracts::parse_cmd::ChainStage;
    assert!(
        chain
            .attempts
            .iter()
            .any(|attempt| attempt.stage == Some(ChainStage::Parse)),
        "处理链有解析的尝试"
    );
    assert!(
        chain
            .attempts
            .iter()
            .any(|attempt| attempt.stage == Some(ChainStage::Extract)),
        "处理链有抽取的尝试"
    );
}

#[test]
fn log_004_extract_and_mention_errors_carry_no_values() {
    let fixture = Fixture::new();
    const SENTINEL: &str = "AKIAIOSFODNN7EXAMPLE";
    // 找不到文档（前缀里带一个像密钥的串）：错误信息只有固定文字。
    let error = fail(
        &fixture.engine,
        "extract.run",
        json!({ "doc": format!("doc_{SENTINEL}") }),
    );
    assert!(!error.message.contains(SENTINEL), "{}", error.message);
    assert!(
        !error.hint.as_deref().unwrap_or_default().contains(SENTINEL),
        "{:?}",
        error.hint
    );
    // `--text` 与 `--doc` 同时给：用法错误不回显文本。
    let error = fail(
        &fixture.engine,
        "rule.test",
        json!({ "target": "example.a4-e2e", "text": SENTINEL, "doc": "doc_x" }),
    );
    assert_eq!(error.code, ErrorCode::Usage);
    assert!(!error.message.contains(SENTINEL));
    // 没有这条提及：只有固定文字。
    let error = fail(&fixture.engine, "mention.show", json!({ "id": SENTINEL }));
    assert_eq!(error.code, ErrorCode::NotFound);
    assert!(!error.message.contains(SENTINEL));
    // 写错的游标是用法错误，不是内部错误；错误信息不回显游标。
    let error = fail(
        &fixture.engine,
        "mention.list",
        json!({ "cursor": SENTINEL }),
    );
    assert_eq!(error.code, ErrorCode::Usage);
    assert!(!error.message.contains(SENTINEL));
    // 抽取状态与提及列表的错误都来自库，不含值（这里只验证正常路径的输出里没有别的值）。
    let status: ExtractStatus = ok(&fixture.engine, "extract.status", json!({}));
    assert_eq!(status.mentions.len(), 0);
}

#[test]
fn ext_002_meta_newer_makes_extract_unavailable_without_failing() {
    let fixture = Fixture::new();
    // 库由更新的程序写入：canon_v 比程序大。抽取拒绝运行，但命令整体成功，结果数据里说明原因。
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
    let summary: ExtractSummary = ok(&fixture.engine, "extract.run", json!({}));
    assert_eq!(summary.unavailable, Some(ExtractUnavailable::MetaNewer));
    assert_eq!(summary.documents, 0);
    assert_eq!(summary.op_id, "");
    // `extract status` 照常可读，并给出两边的版本号。
    let status: ExtractStatus = ok(&fixture.engine, "extract.status", json!({}));
    assert_eq!(
        status.db_canon_v,
        Some(clairmap_contracts::ontology::CANON_VERSION + 1)
    );
}

#[path = "extract_status_tests.rs"]
mod status_tests;
