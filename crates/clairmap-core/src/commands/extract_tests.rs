//! 抽取、提及与规则命令里与抽取/提及、遮挡、处理链有关的测试（EXT-001、EXT-002、SEC-012、LOG-004、LOG-005；
//! ADR-0039 D93、D99）。经 `Engine::run_command` 执行；不需要 worker 的用例直接用暂存 IR 喂规则引擎，
//! 端到端用例在设置了 `CLAIRMAP_TEST_WORKER_EXE` 时用真 worker 解析文本。
//!
//! 起真进程的用例要求把带 `test-kinds` 构建的 worker 复制到测试程序旁边的 `runtime` 目录（`install_dirs` 的位置）。

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::OnceLock;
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
use clairmap_contracts::parse_cmd::ParseSummary;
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
use crate::modules::ingest::test_support::write_tx;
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

/// 端到端测试用的规则包：包 ID 用 `example.` 前缀（内置包在步骤 0 之后仍是骨架，命中要靠导入的包）。
/// 一条规则用不带字面量的负字符类（门控列不出来，`rule check` 的 `ungated_rules` 提示它）。
const TEST_PACK: &str = r#"
format_version = 1
id = "example.a4-e2e"
name = "a4 端到端测试规则"
version = "1.0.0"

[[rules]]
id = "ipv4"
name = "IPv4 地址"
category = "network"
severity = "info"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:[0-9]{1,3}[.]){3}[0-9]{1,3}(?-u:\\b)"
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
pattern = "(?-u:\\b)[0-9A-Za-z._%+-]+@[0-9A-Za-z-]+(?:[.][0-9A-Za-z-]+)*[.][A-Za-z]{2,}(?-u:\\b)"
[[rules.examples.positive]]
text = "联系人 security@example.test"
expect = "security@example.test"
[[rules.examples.negative]]
text = "没有邮箱"

[[rules]]
id = "aws-ak"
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
    }
}

/// 直接用 `run_extract`（真规则集，不经假后端）消费队列。
fn extract_direct(fixture: &Fixture, scope: ExtractScope) -> ExtractSummary {
    let runtime = fixture.engine.runtime().expect("运行时");
    let session = fixture.session();
    run_extract(&session, &runtime.global, &request(scope), None).expect("抽取")
}

// ---------------------------------------------------------------------------------------------
// 端到端：真 worker
// ---------------------------------------------------------------------------------------------

/// 把 `CLAIRMAP_TEST_WORKER_EXE` 复制到测试程序旁边的 `runtime` 目录（`install_dirs` 只认那里）。
/// 没有设置时打印一行说明并返回假，用例据此跳过。
fn worker_ready() -> bool {
    static READY: OnceLock<bool> = OnceLock::new();
    *READY.get_or_init(|| {
        let Some(source) = std::env::var_os("CLAIRMAP_TEST_WORKER_EXE") else {
            eprintln!(
                "跳过：没有设置 CLAIRMAP_TEST_WORKER_EXE（cargo build -p clairmap-worker --features test-kinds 后指向它的副本）"
            );
            return false;
        };
        let source = PathBuf::from(source);
        if !source.is_file() {
            eprintln!("跳过：CLAIRMAP_TEST_WORKER_EXE 指向的不是文件");
            return false;
        }
        let Ok(exe) = std::env::current_exe() else {
            eprintln!("跳过：取不到测试程序的位置");
            return false;
        };
        let Some(program) = exe.parent() else {
            eprintln!("跳过：测试程序没有父目录");
            return false;
        };
        let runtime = program.join(crate::infra::sandbox::RUNTIME_SUBDIR);
        if let Err(error) = std::fs::create_dir_all(&runtime) {
            eprintln!("跳过：建运行时目录失败（{:?}）", error.kind());
            return false;
        }
        let target = crate::infra::sandbox::worker_exe(&runtime);
        let temporary = runtime.join(format!(".clairmap-worker.{}", std::process::id()));
        if let Err(error) = std::fs::copy(&source, &temporary)
            .and_then(|_| std::fs::rename(&temporary, &target))
        {
            let _ = std::fs::remove_file(&temporary);
            eprintln!("跳过：复制 worker 失败（{:?}）", error.kind());
            return false;
        }
        true
    })
}

/// 端到端用的文本：文档保留段 IP、虚构邮箱与 AWS 官方文档示例密钥各一个。
const E2E_TEXT: &str = "客户资料摘录\n\
    文档保留段地址：192.0.2.10 与 198.51.100.7\n\
    联系人：security@example.test\n\
    示例访问密钥：AKIAIOSFODNN7EXAMPLE\n";

#[test]
fn ext_002_import_text_then_mentions_listed() {
    if !worker_ready() {
        return;
    }
    let fixture = Fixture::new();
    import_test_pack(&fixture);
    let path = fixture.write("资料/摘录.txt", E2E_TEXT);

    let report: ImportReport = ok(&fixture.engine, "import", json!({ "paths": [path] }));
    assert_eq!(report.counts.imported, 1);
    let parse = report.parse.expect("导入后自动解析");
    assert_eq!(parse.done, 1);
    let extract = parse.extract.expect("解析后自动抽取");
    assert_eq!(extract.trigger, ExtractTrigger::Auto);
    assert_eq!(extract.unavailable, None);
    assert!(extract.mentions_new >= 3, "{extract:?}");

    let listed: MentionList = ok(&fixture.engine, "mention.list", json!({ "limit": 50 }));
    assert!(!listed.masked);
    let types: Vec<EntityType> = listed.items.iter().map(|row| row.entity_type).collect();
    assert!(types.contains(&EntityType::Ip), "{types:?}");
    assert!(types.contains(&EntityType::Email), "{types:?}");
    assert!(types.contains(&EntityType::AccessKey), "{types:?}");
    let secret = listed
        .items
        .iter()
        .find(|row| row.entity_type == EntityType::AccessKey)
        .expect("示例密钥");
    assert_eq!(secret.raw, "AKIAIOSFODNN7EXAMPLE");
    // 示例值与文档保留段的 `example` 标记由内置的 `clairmap.examples` 包提供；步骤 0 的包仍是骨架，
    // 这里只记录而不断言（切片 8 的 b3 填它）。

    // 过滤与分页：按类型、按规则都能缩小到一页；文档 ID 前缀也能用。
    let ips: MentionList = ok(
        &fixture.engine,
        "mention.list",
        json!({ "entity_type": "ip", "limit": 10 }),
    );
    assert!(!ips.items.is_empty());
    assert!(
        ips.items
            .iter()
            .all(|row| row.entity_type == EntityType::Ip)
    );
    let by_rule: MentionList = ok(
        &fixture.engine,
        "mention.list",
        json!({ "rule": "example.a4-e2e/aws-ak" }),
    );
    assert_eq!(by_rule.items.len(), 1);
    let document = report.items[0].document_id.clone().expect("文档 ID");
    let by_doc: MentionList = ok(
        &fixture.engine,
        "mention.list",
        json!({ "doc": &document[..12], "limit": 100 }),
    );
    assert!(by_doc.items.len() >= 3);

    // 下一步建议只插值系统生成的 ID。
    let reply = fixture
        .engine
        .run_command("mention.list", json!({}))
        .expect("mention.list");
    let steps = find("mention.list")
        .expect("mention.list 已登记")
        .suggestions(&reply.data);
    assert!(
        steps
            .iter()
            .any(|step| step.starts_with("clairmap mention show men_")),
        "{steps:?}"
    );
}

#[test]
fn ext_001_reparse_reextracts_and_retires() {
    if !worker_ready() {
        return;
    }
    let fixture = Fixture::new();
    import_test_pack(&fixture);
    let path = fixture.write("资料/摘录.txt", E2E_TEXT);
    let report: ImportReport = ok(&fixture.engine, "import", json!({ "paths": [path] }));
    let document = report.items[0].document_id.clone().expect("文档 ID");
    let before: MentionList = ok(
        &fixture.engine,
        "mention.list",
        json!({ "doc": &document, "limit": 100 }),
    );
    assert!(
        before
            .items
            .iter()
            .any(|row| row.entity_type == EntityType::Ip),
        "第一次抽取有 IP"
    );
    // 停用 IP 规则；重解析后重新抽取，旧 IP 提及退役，其余类型的提及还在。
    let toggle: clairmap_contracts::rule_cmd::RuleToggleResult = ok(
        &fixture.engine,
        "rule.disable",
        json!({ "target": "example.a4-e2e/ipv4" }),
    );
    assert!(!toggle.enabled);
    let reparse: ParseSummary = ok(
        &fixture.engine,
        "doc.reparse",
        json!({ "document": &document }),
    );
    assert_eq!(reparse.done, 1);
    let extract = reparse.extract.expect("重解析后自动抽取");
    assert!(extract.mentions_retired >= 1, "{extract:?}");

    let live: MentionList = ok(
        &fixture.engine,
        "mention.list",
        json!({ "doc": &document, "limit": 100 }),
    );
    assert!(
        !live
            .items
            .iter()
            .any(|row| row.entity_type == EntityType::Ip),
        "停用的规则不再产出 IP"
    );
    assert!(
        live.items
            .iter()
            .any(|row| row.entity_type == EntityType::Email)
    );
    let all: MentionList = ok(
        &fixture.engine,
        "mention.list",
        json!({ "doc": &document, "include_retired": true, "limit": 100 }),
    );
    let retired_ip = all
        .items
        .iter()
        .find(|row| row.entity_type == EntityType::Ip)
        .expect("退役的 IP 提及");
    assert!(retired_ip.retired);
}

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
        &["地址 192.0.2.55，联系人 security@example.test"],
    );
    drop(session);

    // 用真的规则集（`run_extract`，不是假后端）消费解析提交时排下的抽取任务。
    let summary = extract_direct(&fixture, ExtractScope::Queued);
    assert_eq!(summary.unavailable, None);
    assert_eq!(summary.documents, 1);
    assert!(summary.mentions_new >= 2, "{summary:?}");

    let listed: MentionList = ok(
        &fixture.engine,
        "mention.list",
        json!({ "rule": "example.a4-e2e/ipv4", "limit": 100 }),
    );
    assert!(!listed.items.is_empty());
    assert!(
        listed
            .items
            .iter()
            .any(|row| row.rule.as_deref() == Some("example.a4-e2e/ipv4")),
        "命中的规则带包与规则 ID"
    );

    // 提交新一代 IR：旧地址的提及退役，新地址的提及新增。
    let session = fixture.session();
    commit_ir(
        &session,
        DOC_A,
        1,
        &["地址 203.0.113.9，联系人 security@example.test"],
    );
    drop(session);
    let again = extract_direct(&fixture, ExtractScope::Queued);
    assert_eq!(again.documents, 1);
    assert!(again.mentions_new >= 1, "{again:?}");
    assert!(again.mentions_retired >= 1, "{again:?}");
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
            assert_eq!(row.raw, SECRET_IP, "普通类型照常显示");
        }
    }
    let text = serde_json::to_string(&listed).expect("序列化");
    assert!(!text.contains(SECRET_AK), "遮挡后的输出里没有原值");

    let secret = listed
        .items
        .iter()
        .find(|row| row.entity_type == EntityType::AccessKey)
        .expect("密钥提及");
    let detail: clairmap_contracts::extract_cmd::MentionDetail =
        ok(&fixture.engine, "mention.show", json!({ "id": secret.id }));
    assert!(detail.masked);
    assert_eq!(detail.mention.raw, MENTION_MASK);
    assert_eq!(detail.mention.normalized, MENTION_MASK, "规范值同样遮挡");
    let text = serde_json::to_string(&detail).expect("序列化");
    assert!(!text.contains(SECRET_AK), "遮挡后的输出里没有原值");

    // `rule test` 的命中同样按遮挡模式处理（秘密类型的原文与规范值）。
    import_test_pack(&fixture);
    let result: clairmap_contracts::rule_cmd::RuleTestResult = ok(
        &fixture.engine,
        "rule.test",
        json!({ "target": "example.a4-e2e", "text": format!("密钥 {SECRET_AK}") }),
    );
    assert!(result.masked);
    let hit = result
        .hits
        .iter()
        .find(|hit| hit.entity_type == Some(EntityType::AccessKey))
        .expect("密钥命中");
    assert_eq!(hit.raw, MENTION_MASK);
    if hit.normalized.is_some() {
        assert_eq!(hit.normalized.as_deref(), Some(MENTION_MASK));
    }
    let text = serde_json::to_string(&result).expect("序列化");
    assert!(!text.contains(SECRET_AK), "遮挡后的输出里没有原值");
}

// ---------------------------------------------------------------------------------------------
// 状态、处理链与错误信息
// ---------------------------------------------------------------------------------------------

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

    // 停用一条规则：规则集指纹变了，文档按旧指纹抽取。`--stale` 只重抽这些文档。
    let _: clairmap_contracts::rule_cmd::RuleToggleResult = ok(
        &fixture.engine,
        "rule.disable",
        json!({ "target": "example.a4-e2e/email" }),
    );
    let status: ExtractStatus = ok(&fixture.engine, "extract.status", json!({}));
    assert_eq!(status.documents_stale, 1);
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
fn log_005_doc_show_lists_extract_attempts() {
    let fixture = Fixture::new();
    import_test_pack(&fixture);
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
