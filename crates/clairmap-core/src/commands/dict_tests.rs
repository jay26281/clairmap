//! 词典命令的测试（EXT-001、EXT-013、LOG-003、LOG-004；ADR-0039 D97）：导入、删除、列出、两级合并、
//! 换词典后提及 ID 与实体 ID 不变、审计与错误里不带条目。经 `Engine::run_command` 执行；不需要 worker
//! （IR 直接写进项目库）。样例值全部虚构。

use std::collections::BTreeSet;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::extract_cmd::{ExtractTrigger, MentionDetail, MentionList};
use clairmap_contracts::ir::{BlockKind, Locator, ParserInfo, TextEncoding, TextOrigin};
use clairmap_contracts::rule_cmd::{DictImportResult, DictList, DictRemoveResult, DictScope};
use clairmap_contracts::worker::{AttemptResult, DoneStats};
use clairmap_rules::pack::text_digest;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;
use crate::Engine;
use crate::infra::db::hex_lower;
use crate::infra::ids::HmacIds;
use crate::infra::jobs::{self, JobKind, TreeBudget};
use crate::infra::sandbox::AttemptOutcome;
use crate::infra::sandbox::validate::{AcceptedBlock, AcceptedHead, block_id, locator_jcs};
use crate::infra::sandbox::{StagedBlocks, StagedIr};
use crate::modules::audit::list_events;
use crate::modules::extract::{self, ExtractRequest, ExtractScope, active_ruleset};
use crate::modules::ingest::test_support::write_tx;
use crate::modules::parse;
use crate::modules::project::ProjectSession;
use crate::runtime::test_support::Env;

// ---------------------------------------------------------------------------------------------
// 测试数据（全部虚构）
// ---------------------------------------------------------------------------------------------

const ACCOUNTS_V1: &str = r#"
format_version = 1
id = "example.accounts"
name = "虚构系统的账号词"
version = "1.0.0"
kind = "keywords"
produces = "account"
case_insensitive = true
whole_word = true

[[entries]]
key = "zta4backup"

[[entries]]
key = "zta4deploy"
attributes = [{ name = "account_kind", value = "service" }]
"#;

const ACCOUNTS_PROJECT: &str = r#"
format_version = 1
id = "example.accounts"
name = "虚构系统的账号词（项目层）"
version = "1.1.0"
kind = "keywords"
produces = "account"
case_insensitive = true
whole_word = true

[[entries]]
key = "zta4backup"

[[entries]]
key = "zta4audit"
"#;

const ACCOUNTS_V2: &str = r#"
format_version = 1
id = "example.accounts"
name = "虚构系统的账号词"
version = "2.0.0"
kind = "keywords"
produces = "account"
case_insensitive = true
whole_word = true

[[entries]]
key = "zta4backup"

[[entries]]
key = "zta4release"
"#;

/// 平台自有域名（项目层）：换上它之后，落在 `zta4demo.example` 下的域名提及带 `scope = platform_owned`。
const OWNED: &str = r#"
format_version = 1
id = "example.owned"
name = "虚构平台的自有域名"
version = "1.0.0"
kind = "platform_owned"
case_insensitive = true

[[entries]]
key = "zta4demo.example"
value = "zta4demo"
"#;

const DOC: &str = "doc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PARSER_TAG: &str = "clairmap.text@1";
const TEXT: &str =
    "run as zta4backup then zta4deploy, zta4audit and zta4release; see cdn.zta4demo.example";

// ---------------------------------------------------------------------------------------------
// 辅助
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

fn failure(engine: &Engine, name: &str, params: Value) -> CommandError {
    match engine.run_command(name, params) {
        Err(error) => error,
        Ok(reply) => panic!("{name} 应失败：{:?}", reply.error),
    }
}

fn import_global(fixture: &Fixture, name: &str, body: &str) -> DictImportResult {
    let path = fixture.write(name, body);
    ok(&fixture.engine, "dict.import", json!({ "path": path }))
}

fn import_project(fixture: &Fixture, name: &str, body: &str) -> DictImportResult {
    let path = fixture.write(name, body);
    ok(
        &fixture.engine,
        "dict.import",
        json!({ "path": path, "to_project": true }),
    )
}

fn dict_list(fixture: &Fixture) -> DictList {
    ok(&fixture.engine, "dict.list", json!({}))
}

fn row(list: &DictList, id: &str) -> Option<clairmap_contracts::rule_cmd::DictRow> {
    list.items.iter().find(|row| row.id == id).cloned()
}

fn sha_of(document_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(document_id.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 把一段文本作为一份文档的 IR 直接写进项目库（不经 worker），并排上抽取任务。
fn commit_ir(session: &ProjectSession, document_id: &str, text: &str) {
    let locator = Locator {
        line_start: Some(1),
        line_end: Some(1),
        ..Locator::default()
    };
    let blocks = vec![AcceptedBlock {
        index: 0,
        id: block_id(&sha_of(document_id), PARSER_TAG, &locator_jcs(&locator), 0),
        parent: None,
        kind: BlockKind::Paragraph,
        text: text.to_string(),
        locator,
        hidden: None,
        origin: TextOrigin::Native,
        confidence: None,
    }];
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
            blocks: 1,
            ..DoneStats::default()
        },
        blocks: StagedBlocks::Memory(blocks),
        children: Vec::new(),
        external_refs: Vec::new(),
    };
    write_tx(session, |tx| {
        crate::modules::ingest::test_support::seed_document(tx, document_id)?;
        jobs::enqueue_once(tx, JobKind::Parse, document_id, 0)?;
        let claimed = jobs::claim_next_excluding(
            tx,
            "op-parse-b2-dict",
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

/// 跑一次抽取：`reextract` 为假只消费队列（首次），为真给这份文档排新代次（换词典之后）。
fn extract(fixture: &Fixture, reextract: bool) {
    let runtime = fixture.engine.runtime().expect("运行时");
    let session = fixture.session();
    extract::run_extract(
        &session,
        &runtime.global,
        &ExtractRequest {
            trigger: ExtractTrigger::Manual,
            scope: if reextract {
                ExtractScope::Document(DOC.to_string())
            } else {
                ExtractScope::Queued
            },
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
}

type Mention = (String, String, Option<String>, Option<String>);

/// 活着的提及（原文，提及 ID，规范值，规则），按原文排序。
fn mentions(fixture: &Fixture) -> Vec<Mention> {
    // 不按文档筛（这份 IR 没有经过导入，`ing_document` 里没有它的行）：项目里只有这一份文档。
    let list: MentionList = ok(&fixture.engine, "mention.list", json!({ "limit": 100 }));
    let mut rows: Vec<Mention> = list
        .items
        .iter()
        .map(|row| {
            (
                row.raw.clone(),
                row.id.clone(),
                row.normalized.clone(),
                row.rule.clone(),
            )
        })
        .collect();
    rows.sort();
    rows
}

fn has(fixture: &Fixture, raw: &str) -> bool {
    mentions(fixture)
        .iter()
        .any(|(found, _, _, _)| found == raw)
}

fn mention_detail(fixture: &Fixture, id: &str) -> MentionDetail {
    ok(&fixture.engine, "mention.show", json!({ "id": id }))
}

fn attr(detail: &MentionDetail, name: &str) -> Option<String> {
    detail
        .mention
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.clone())
}

/// 用项目的 ID 密钥算这批提及的实体 ID（与切片 9 的实体表同一函数：类型、canon_v 与规范值）。
fn entity_ids(fixture: &Fixture, rows: &[Mention]) -> Vec<String> {
    let session = fixture.session();
    let ids = HmacIds::new(session.keys.id_key());
    rows.iter()
        .map(|(_, id, normalized, _)| {
            let detail = mention_detail(fixture, id);
            let canon_v = detail.mention.canon_v.unwrap_or(1);
            ids.entity_id(
                detail.mention.entity_type,
                canon_v,
                normalized.as_deref().unwrap_or(&detail.mention.raw),
            )
            .expect("实体 ID")
        })
        .collect()
}

/// 一条链上 `rule_change` 事件的 detail（要求全部成功、经 CLI）。
fn rule_change_details(db: &crate::infra::db::Db) -> Vec<Value> {
    list_events(db)
        .expect("事件")
        .into_iter()
        .filter(|event| event.action == "rule_change")
        .map(|event| {
            assert_eq!(event.outcome, "success");
            assert_eq!(event.via, "cli");
            event.detail.expect("有 detail")
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// 两级词典与抽取
// ---------------------------------------------------------------------------------------------

/// 项目层的关键词词典合成规则 `dict/<词典 ID>`，在项目里抽得到提及；`dict list` 列出它（项目层）。
// REQ: EXT-001
#[test]
fn ext_001_project_dictionary_keywords_produce_mentions() {
    let fixture = Fixture::new();
    let result = import_project(&fixture, "accounts.dict.toml", ACCOUNTS_PROJECT);
    assert_eq!(result.dict.id, "example.accounts");
    assert_eq!(result.dict.scope, DictScope::Project);
    assert_eq!(result.dict.entries, 2);
    assert!(result.dict.enabled && !result.dict.signed);
    assert!(result.replaced.is_none());
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);

    let list = dict_list(&fixture);
    let accounts = row(&list, "example.accounts").expect("列出项目词典");
    assert_eq!(accounts.version, "1.1.0");
    assert_eq!(accounts.scope, DictScope::Project);
    assert_eq!(accounts.entries, 2);
    let builtin = row(&list, "clairmap.weak-password").expect("内置词典也在列");
    assert_eq!(builtin.scope, DictScope::Builtin);
    assert!(builtin.signed && builtin.enabled);
    assert!(
        row(&list, "clairmap.public-suffix").is_some_and(|row| row.entries > 1000),
        "内置公共后缀词典有数据"
    );

    let session = fixture.session();
    commit_ir(&session, DOC, TEXT);
    drop(session);
    extract(&fixture, false);
    let found = mentions(&fixture);
    let accounts: Vec<&Mention> = found
        .iter()
        .filter(|(_, _, _, rule)| rule.as_deref() == Some("dict/example.accounts"))
        .collect();
    assert_eq!(accounts.len(), 2, "zta4backup 与 zta4audit：{found:?}");
    assert!(
        accounts
            .iter()
            .all(|(raw, _, _, _)| raw == "zta4backup" || raw == "zta4audit")
    );
}

/// 全局与项目两层合并：同一 ID 版本高者生效（项目层更高时项目层的生效，全局层更高时全局层的生效，
/// 版本相同时项目层的生效）；`dict list` 只列生效的那一版。
// REQ: EXT-001
#[test]
fn ext_001_global_and_project_levels_merge_by_version() {
    let fixture = Fixture::new();
    let result = import_global(&fixture, "accounts.dict.toml", ACCOUNTS_V1);
    assert_eq!(result.dict.scope, DictScope::Global);
    let session = fixture.session();
    commit_ir(&session, DOC, TEXT);
    drop(session);
    extract(&fixture, false);
    assert!(has(&fixture, "zta4backup") && has(&fixture, "zta4deploy"));
    assert!(!has(&fixture, "zta4audit") && !has(&fixture, "zta4release"));

    // 项目层 v1.1.0 更高：项目层的生效，zta4deploy 不再命中、zta4audit 命中。
    let result = import_project(&fixture, "accounts-project.dict.toml", ACCOUNTS_PROJECT);
    assert!(
        result.replaced.is_none(),
        "另一层没有同 ID 的词典，不算覆盖"
    );
    let accounts = row(&dict_list(&fixture), "example.accounts").expect("列出生效的");
    assert_eq!(
        (accounts.version.as_str(), accounts.scope),
        ("1.1.0", DictScope::Project)
    );
    extract(&fixture, true);
    assert!(has(&fixture, "zta4backup") && has(&fixture, "zta4audit"));
    assert!(!has(&fixture, "zta4deploy"), "旧版本的词条不再命中");

    // 全局层 v2.0.0 更高：全局层的生效。
    let result = import_global(&fixture, "accounts.dict.toml", ACCOUNTS_V2);
    assert_eq!(
        result.replaced.as_deref(),
        Some("1.0.0"),
        "覆盖了全局层的旧版本"
    );
    let accounts = row(&dict_list(&fixture), "example.accounts").expect("列出生效的");
    assert_eq!(
        (accounts.version.as_str(), accounts.scope),
        ("2.0.0", DictScope::Global)
    );
    extract(&fixture, true);
    assert!(has(&fixture, "zta4release") && !has(&fixture, "zta4audit"));

    // 删除全局层的：项目层的那一版回来生效。
    let removed: DictRemoveResult = ok(
        &fixture.engine,
        "dict.remove",
        json!({ "id": "example.accounts" }),
    );
    assert!(removed.removed);
    let accounts = row(&dict_list(&fixture), "example.accounts").expect("列出生效的");
    assert_eq!(
        (accounts.version.as_str(), accounts.scope),
        ("1.1.0", DictScope::Project)
    );
    extract(&fixture, true);
    assert!(has(&fixture, "zta4audit") && !has(&fixture, "zta4release"));

    // 全局层导入同版本：版本相同时项目层的生效。
    let same = ACCOUNTS_V1.replace("version = \"1.0.0\"", "version = \"1.1.0\"");
    let result = import_global(&fixture, "accounts.dict.toml", &same);
    assert!(result.replaced.is_none(), "全局层刚才已删除，没有旧版本");
    let accounts = row(&dict_list(&fixture), "example.accounts").expect("列出生效的");
    assert_eq!(accounts.scope, DictScope::Project, "同版本时项目层生效");
    // 删除项目层的之后全局层的生效。
    let removed: DictRemoveResult = ok(
        &fixture.engine,
        "dict.remove",
        json!({ "id": "example.accounts", "from_project": true }),
    );
    assert!(removed.removed);
    let accounts = row(&dict_list(&fixture), "example.accounts").expect("列出生效的");
    assert_eq!(
        (accounts.version.as_str(), accounts.scope),
        ("1.1.0", DictScope::Global)
    );
}

/// 换词典前后同一文档的提及 ID、规范值与实体 ID 不变，变的只是属性（与匹配键，见规则 crate 的测试）：
/// 导入平台自有域名词典后，域名提及多了 `scope = platform_owned` 与 `platform`。
// REQ: EXT-013
#[test]
fn ext_013_dictionary_update_keeps_mention_and_entity_ids() {
    let fixture = Fixture::new();
    import_global(&fixture, "accounts.dict.toml", ACCOUNTS_V1);
    let session = fixture.session();
    commit_ir(&session, DOC, TEXT);
    drop(session);
    extract(&fixture, false);
    let before = mentions(&fixture);
    let domain_id = before
        .iter()
        .find(|(raw, _, _, _)| raw == "cdn.zta4demo.example")
        .expect("域名提及")
        .1
        .clone();
    let before_detail = mention_detail(&fixture, &domain_id);
    assert_eq!(attr(&before_detail, "scope"), None, "换词典前没有平台属性");
    let common: Vec<Mention> = before
        .iter()
        .filter(|(raw, _, _, _)| raw == "zta4backup" || raw == "cdn.zta4demo.example")
        .cloned()
        .collect();
    assert_eq!(common.len(), 2, "{before:?}");
    let before_entities = entity_ids(&fixture, &common);

    // 换词典：账号词典升到 v2（词条变了一半），再导入一个平台自有域名词典。
    import_global(&fixture, "accounts.dict.toml", ACCOUNTS_V2);
    import_project(&fixture, "owned.dict.toml", OWNED);
    extract(&fixture, true);
    let after = mentions(&fixture);
    // 两边都有的提及（zta4backup 与域名）：ID、规范值、规则逐一相同。
    for expected in &common {
        assert!(
            after.contains(expected),
            "提及 {expected:?} 换词典后 ID、规范值与规则不变：{after:?}"
        );
    }
    // 域名提及的规范值不变，属性多了平台标注。
    let after_detail = mention_detail(&fixture, &domain_id);
    assert_eq!(
        after_detail.mention.normalized,
        before_detail.mention.normalized
    );
    assert_eq!(
        attr(&after_detail, "scope").as_deref(),
        Some("platform_owned")
    );
    assert_eq!(attr(&after_detail, "platform").as_deref(), Some("zta4demo"));
    // 实体 ID 由类型、canon_v 与规范值算出，不读词典。
    assert_eq!(entity_ids(&fixture, &common), before_entities);
    // 词条变了的那些：旧提及退役、新提及出现。
    assert!(has(&fixture, "zta4release"));
    assert!(!has(&fixture, "zta4deploy"));
}

// ---------------------------------------------------------------------------------------------
// 审计与错误信息
// ---------------------------------------------------------------------------------------------

/// 导入与删除都在同一事务记 `rule_change`（全局层记在全局链，项目层记在项目链）：detail 只有词典 ID、版本、
/// 用途、词条数、层级、是否签名与是否覆盖 / 删除，不含条目；删除不存在的词典也记一条（`removed = false`）。
// REQ: LOG-003
#[test]
fn log_003_dict_import_and_remove_audited() {
    let fixture = Fixture::new();
    let runtime = fixture.engine.runtime().expect("运行时");
    let global_before = rule_change_details(&runtime.global).len();
    let project_before = rule_change_details(&fixture.session().db).len();
    import_global(&fixture, "accounts.dict.toml", ACCOUNTS_V1);
    import_global(&fixture, "accounts.dict.toml", ACCOUNTS_V2);
    import_project(&fixture, "owned.dict.toml", OWNED);
    let removed: DictRemoveResult = ok(
        &fixture.engine,
        "dict.remove",
        json!({ "id": "example.accounts" }),
    );
    assert!(removed.removed);
    let missing: DictRemoveResult = ok(
        &fixture.engine,
        "dict.remove",
        json!({ "id": "example.nothere" }),
    );
    assert!(!missing.removed);

    let global = rule_change_details(&runtime.global);
    assert_eq!(global.len(), global_before + 4, "{global:?}");
    let details = &global[global_before..];
    assert_eq!(details[0]["dict"], "example.accounts");
    assert_eq!(details[0]["version"], "1.0.0");
    assert_eq!(details[0]["kind"], "keywords");
    assert_eq!(details[0]["entries"], 2);
    assert_eq!(details[0]["scope"], "global");
    assert_eq!(details[0]["signed"], false);
    assert_eq!(details[0]["replaced"], false);
    assert_eq!(details[1]["replaced"], true, "覆盖了旧版本");
    assert_eq!(details[1]["version"], "2.0.0");
    assert_eq!(details[2]["removed"], true);
    assert_eq!(details[2]["scope"], "global");
    assert_eq!(details[3]["removed"], false);
    let project = rule_change_details(&fixture.session().db);
    assert_eq!(project.len(), project_before + 1, "{project:?}");
    let project = &project[project_before..];
    assert_eq!(project[0]["dict"], "example.owned");
    assert_eq!(project[0]["scope"], "project");
    assert_eq!(project[0]["kind"], "platform_owned");
    assert_eq!(project[0]["entries"], 1);
    let text = serde_json::to_string(&(details, project)).expect("序列化");
    for entry in ["zta4backup", "zta4deploy", "zta4demo", "虚构"] {
        assert!(!text.contains(entry), "审计事件不含词条与名称：{text}");
    }
}

/// 词典命令的错误信息与输出不含词条内容：语法错误的文件、超长词条、拼错属性值的弱口令词典（告警里只有位置）、
/// 保留前缀、找不到的文件与超过 8 MiB 的文件。错误只带问题代码、词典 ID、字段与行号。
// REQ: LOG-004
#[test]
fn log_004_dict_errors_carry_no_entries() {
    let fixture = Fixture::new();
    const SECRET: &str = "Fictional-Pw-4711";
    // 末尾语法错误的弱口令词典：前面有一个口令形态的词条。
    let broken = format!(
        "format_version = 1\nid = \"example.weak\"\nname = \"弱口令\"\nversion = \"1.0.0\"\nkind = \"weak_password\"\n\n[[entries]]\nkey = \"{SECRET}\"\nvalue = [\n"
    );
    let path = fixture.write("broken.dict.toml", &broken);
    let error = failure(&fixture.engine, "dict.import", json!({ "path": &path }));
    assert_eq!(error.code, ErrorCode::CheckFailed);
    let info = error.info();
    assert!(info.message.contains('1'), "{}", info.message);
    assert!(!info.message.contains(SECRET), "{}", info.message);
    let hint = info.hint.as_deref().unwrap_or_default();
    assert!(hint.contains("syntax") && hint.contains("行"), "{hint}");
    assert!(!hint.contains(SECRET), "{hint}");

    // 词条级错误：超长的词条不进索引，导入被拒；错误里只有位置。
    let long = format!(
        "format_version = 1\nid = \"example.weak\"\nname = \"弱口令\"\nversion = \"1.0.0\"\nkind = \"weak_password\"\n\n[[entries]]\nkey = \"{SECRET}\"\n\n[[entries]]\nkey = \"{}\"\n",
        "x".repeat(300)
    );
    let path = fixture.write("long.dict.toml", &long);
    let error = failure(&fixture.engine, "dict.import", json!({ "path": &path }));
    assert_eq!(error.code, ErrorCode::CheckFailed);
    let info = error.info();
    assert!(
        !info.message.contains(SECRET) && !info.message.contains(&"x".repeat(40)),
        "{}",
        info.message
    );
    assert!(
        info.hint
            .as_deref()
            .unwrap_or_default()
            .contains("entries[1].key"),
        "{:?}",
        info.hint
    );

    // 拼错属性值：只告警，导入成功；告警里只有代码与位置，结果与 `dict list` 的输出里也没有词条。
    let typo = format!(
        "format_version = 1\nid = \"example.weak\"\nname = \"弱口令\"\nversion = \"1.0.0\"\nkind = \"weak_password\"\n\n[[entries]]\nkey = \"{SECRET}\"\nattributes = [{{ name = \"credential_kind\", value = \"passwordd\" }}]\n"
    );
    let path = fixture.write("typo.dict.toml", &typo);
    let result: DictImportResult = ok(&fixture.engine, "dict.import", json!({ "path": &path }));
    assert_eq!(result.warnings.len(), 1, "{:?}", result.warnings);
    assert_eq!(
        result.warnings[0].field.as_deref(),
        Some("entries[0].attributes[0].value")
    );
    let text = serde_json::to_string(&result).expect("序列化");
    assert!(
        !text.contains(SECRET) && !text.contains("passwordd"),
        "{text}"
    );
    let list_text = serde_json::to_string(&dict_list(&fixture)).expect("序列化");
    assert!(!list_text.contains(SECRET), "{list_text}");

    // 官方保留前缀：拒绝，错误只有固定文字。
    let reserved = ACCOUNTS_V1.replace("example.accounts", "clairmap.a4-fake");
    let path = fixture.write("reserved.dict.toml", &reserved);
    let error = failure(&fixture.engine, "dict.import", json!({ "path": &path }));
    assert_eq!(error.code, ErrorCode::Denied);
    assert!(!error.info().message.contains("zta4backup"));

    // 找不到的文件；超过 8 MiB 的文件。
    let error = failure(
        &fixture.engine,
        "dict.import",
        json!({ "path": fixture.env.root().join("nope.dict.toml").display().to_string() }),
    );
    assert_eq!(error.code, ErrorCode::NotFound);
    let big: String = "# ".to_string() + &"#".repeat((8 << 20) + 1);
    let path = fixture.write("big.dict.toml", &big);
    let error = failure(&fixture.engine, "dict.import", json!({ "path": &path }));
    assert_eq!(error.code, ErrorCode::Usage);
    assert!(error.info().message.contains("8 MiB"));

    // 删除时 ID 为空：用法错误；删除不存在的词典：成功、`removed` 为假。
    let error = failure(&fixture.engine, "dict.remove", json!({ "id": "  " }));
    assert_eq!(error.code, ErrorCode::Usage);
    let removed: DictRemoveResult = ok(
        &fixture.engine,
        "dict.remove",
        json!({ "id": "example.nothere" }),
    );
    assert!(!removed.removed);
}

/// `dict remove` 的 ID 先按形态校验（与导入同一条规则）：不是反向域名的 ID 是用法错误，不进写事务、
/// 不写审计——之前要到审计字段的校验才失败，用户看到的是“审计写入失败”。
// REQ: EXT-013
// REQ: LOG-003
#[test]
fn ext_013_dict_remove_rejects_malformed_ids_before_writing() {
    let fixture = Fixture::new();
    let runtime = fixture.engine.runtime().expect("运行时");
    let global_before = list_events(&runtime.global).expect("事件").len();
    let project_before = list_events(&fixture.session().db).expect("事件").len();
    for bad in [
        "single",
        "Example.Custom",
        "clairmap..network",
        "-a.b",
        "a.b-",
        "a.b c",
    ] {
        for from_project in [false, true] {
            let mut params = json!({ "id": bad });
            if from_project {
                params["from_project"] = Value::Bool(true);
            }
            let error = failure(&fixture.engine, "dict.remove", params);
            assert_eq!(error.code, ErrorCode::Usage, "{bad}");
        }
    }
    assert_eq!(
        list_events(&runtime.global).expect("事件").len(),
        global_before,
        "全局库没有新增审计事件"
    );
    assert_eq!(
        list_events(&fixture.session().db).expect("事件").len(),
        project_before,
        "项目库没有新增审计事件"
    );
    // 合规的 ID 照常执行：首尾的空白不算 ID 的一部分；删除不存在的词典成功、`removed` 为假。
    let removed: DictRemoveResult = ok(
        &fixture.engine,
        "dict.remove",
        json!({ "id": " example.nothere " }),
    );
    assert_eq!(removed.id, "example.nothere");
    assert!(!removed.removed);
}

/// 同一 ID 在两层各导入过不同的版本：组成里只列生效的那一版（版本高者），摘要跟着那一版走——
/// 不是后处理的项目层那一行的摘要。
// REQ: EXT-013
#[test]
fn ext_013_ruleset_dictionary_digest_follows_the_selected_version() {
    let fixture = Fixture::new();
    import_global(&fixture, "accounts.dict.toml", ACCOUNTS_V2);
    import_project(&fixture, "accounts.dict.toml", ACCOUNTS_PROJECT);
    let runtime = fixture.engine.runtime().expect("运行时");
    let session = fixture.session();
    let active = session
        .db
        .read(|project| {
            Ok(runtime
                .global
                .read(|global| active_ruleset(global, Some(project))))
        })
        .expect("读项目库")
        .expect("装配");
    let entry = |active: &extract::ActiveRuleset| {
        active
            .composition
            .dictionaries
            .iter()
            .find(|entry| entry.id == "example.accounts")
            .cloned()
            .expect("组成里有这个词典")
    };
    // 全局层是 2.0.0、项目层是 1.1.0：生效的是全局层那一版，摘要也是它的。
    let selected = entry(&active);
    assert_eq!(selected.version, "2.0.0");
    assert_eq!(
        selected.digest,
        hex_lower(&text_digest(ACCOUNTS_V2)),
        "摘要跟着选中的那一版"
    );
    assert_ne!(
        selected.digest,
        hex_lower(&text_digest(ACCOUNTS_PROJECT)),
        "不是后处理的项目层那一行的摘要"
    );
    assert_eq!(
        active.composition.dictionaries.len(),
        clairmap_rules::builtin::dictionaries().len() + 1,
        "同一 ID 的两版只列生效的一版"
    );
}

/// 导入之后被改坏的词典：装配时整条跳过（抽取照常进行），`dict list` 里坏行照列、词条数记 0，doctor 对两层
/// 各报一条 `RULE_PACK_INVALID`（同一 ID 在两层都坏时只报一次）。
// REQ: EXT-013
#[test]
fn ext_013_doctor_reports_dictionaries_skipped_at_assembly() {
    use clairmap_contracts::system::{DoctorReport, FindingLevel};

    let fixture = Fixture::new();
    import_global(&fixture, "accounts.dict.toml", ACCOUNTS_V1);
    import_project(&fixture, "accounts-project.dict.toml", ACCOUNTS_PROJECT);
    import_project(&fixture, "owned.dict.toml", OWNED);
    let session = fixture.session();
    commit_ir(&session, DOC, TEXT);
    drop(session);
    extract(&fixture, false);
    assert!(has(&fixture, "zta4backup") && has(&fixture, "zta4audit"));

    // 改坏三行：全局层与项目层各一个 `example.accounts`，项目层另一个 `example.owned`。
    let runtime = fixture.engine.runtime().expect("运行时");
    extract::set_dict_source_for_test(&runtime.global, "example.accounts", false, "这不是 TOML [")
        .expect("改坏全局词典");
    let session = fixture.session();
    extract::set_dict_source_for_test(&session.db, "example.accounts", true, "这不是 TOML [")
        .expect("改坏项目词典");
    extract::set_dict_source_for_test(&session.db, "example.owned", true, "这不是 TOML [")
        .expect("改坏项目词典");
    drop(session);

    // 列表照常：坏行照列、词条数记 0；同一 ID 的两行只列一行。
    let list = dict_list(&fixture);
    assert_eq!(row(&list, "example.accounts").expect("坏行照列").entries, 0);
    assert_eq!(row(&list, "example.owned").expect("坏行照列").entries, 0);

    // 抽取照常进行，坏词典的词条不再命中。
    extract(&fixture, true);
    assert!(
        !has(&fixture, "zta4backup") && !has(&fixture, "zta4audit"),
        "{:?}",
        mentions(&fixture).len()
    );

    // doctor：全局层一条、项目层一条，都是警告；同一 ID 在两层都坏时只报一次。
    let reply = fixture
        .engine
        .run_command("doctor", Value::Null)
        .expect("doctor 有报告");
    let report: DoctorReport = serde_json::from_value(reply.data.clone()).expect("自检报告");
    let invalid: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.code == crate::doctor::codes::RULE_PACK_INVALID)
        .collect();
    assert_eq!(invalid.len(), 2, "{:?}", report.findings);
    for finding in &invalid {
        assert_eq!(finding.level, FindingLevel::Warning);
        assert!(
            finding.message.contains("导入的词典"),
            "{}",
            finding.message
        );
    }
    assert!(
        invalid
            .iter()
            .any(|finding| finding.message.contains("example.accounts"))
            && invalid
                .iter()
                .any(|finding| finding.message.contains("example.owned"))
    );
}

/// 一致性：三个命令都已登记，组 `dict` 排在 `rule` 之后（ARC-007 的命令行形态由参数类型派生）。
#[test]
fn arc_007_dict_commands_are_registered_after_rule() {
    let specs = super::registry();
    let names: Vec<&str> = specs.iter().map(|spec| spec.name).collect();
    let at = |name: &str| {
        names
            .iter()
            .position(|found| *found == name)
            .unwrap_or_else(|| panic!("{name} 已登记"))
    };
    assert!(
        at("rule.disable") < at("dict.list")
            && at("dict.list") < at("dict.import")
            && at("dict.import") < at("dict.remove")
            && at("dict.remove") < at("password.add"),
        "{names:?}"
    );
    assert!(
        super::groups()
            .windows(2)
            .any(|pair| pair[0].name == "rule" && pair[1].name == "dict"),
        "dict 组紧跟 rule 组"
    );
}
