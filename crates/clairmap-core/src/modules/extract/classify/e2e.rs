//! YARA 分类的端到端用例：起真实的 `yara` worker（生产形态的 worker，或带 `test-kinds` 的 worker），走真实的沙箱与
//! `infra::sandbox` 的启动、等级判定与并发；抽取用真实的规则集（内置包 + 测试包里的 YARA 规则）。
//!
//! 要设置 `CLAIRMAP_TEST_PROD_WORKER_EXE`（生产构建的 `clairmap-worker`）或 `CLAIRMAP_TEST_WORKER_EXE`（带 `test-kinds` 的
//! 构建）；都没有时打印一行后跳过——跳过不算跑过。
//!
//! 夹具：`Env` 里的项目（`TestProject`），文档经导入模块登记（输入对象在对象存储里），IR 直接写进解析表（不起解析器：
//! 这里测的是分类），抽取与分类经 `extract::run_extract`，沙箱环境由测试给出（命令层从程序目录取，测试二进制的旁边没有 worker）。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use clairmap_contracts::audit::Via;
use clairmap_contracts::config::{SandboxConfig, SandboxLevel};
use clairmap_contracts::extract_cmd::{ClassifySummary, ExtractTrigger};
use clairmap_contracts::ir::{BlockKind, Locator, ParserInfo, TextEncoding, TextOrigin};
use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode, RuleCheckReport};
use clairmap_contracts::worker::{AttemptResult, DoneStats};
use serde_json::json;

use super::*;
use crate::infra::db::{Param, hex_lower};
use crate::infra::jobs::TreeBudget;
use crate::infra::sandbox::session::TaskContext;
use crate::infra::sandbox::validate::{AcceptedBlock, AcceptedHead, block_id, locator_jcs};
use crate::infra::sandbox::{
    RUNTIME_CAPABILITY, RUNTIME_SUBDIR, StagedBlocks, StagedIr, worker_exe,
};
use crate::modules::extract::{
    ExtractRequest, ExtractScope, RuleAdminError, active_ruleset, check_pack, document_extraction,
    import_pack, rule_list, rule_toggle,
};
use crate::modules::ingest::test_support::TestProject;

/// 生产构建的 worker 可执行文件的环境变量。
const PROD_WORKER_ENV: &str = "CLAIRMAP_TEST_PROD_WORKER_EXE";
/// 带 `test-kinds` 构建的 worker 可执行文件的环境变量。
const WORKER_ENV: &str = "CLAIRMAP_TEST_WORKER_EXE";

/// 真实的 worker：先找生产形态的，再找带 `test-kinds` 的；都没有时打印一行并返回 `None`（用例直接返回，算跳过）。
fn need_worker() -> Option<PathBuf> {
    for name in [PROD_WORKER_ENV, WORKER_ENV] {
        if let Some(path) = std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_file())
        {
            return Some(path);
        }
    }
    eprintln!(
        "跳过：没有设置 {PROD_WORKER_ENV} 或 {WORKER_ENV}（真实的 clairmap-worker 可执行文件）"
    );
    None
}

/// 临时的安装（与 `infra::sandbox` 的用例同一个布局）：程序目录、它下面的 `runtime` 子目录（worker 的副本）、密钥目录。
struct Install {
    dir: tempfile::TempDir,
    keys: tempfile::TempDir,
    runtime: PathBuf,
}

impl Install {
    fn new(exe: &Path) -> Self {
        let dir = tempfile::tempdir().expect("程序目录");
        let keys = tempfile::tempdir().expect("密钥目录");
        let runtime = dir.path().join(RUNTIME_SUBDIR);
        std::fs::create_dir(&runtime).expect("运行时目录");
        std::fs::copy(exe, worker_exe(&runtime)).expect("复制 worker");
        clairmap_platform::sandbox::grant_runtime_dir(&runtime, RUNTIME_CAPABILITY)
            .expect("授权运行时目录");
        Self { dir, keys, runtime }
    }

    /// 分类的沙箱环境：最低等级 L0（这组用例不依赖本机等级），1 个 worker，60 秒时限。
    fn env(&self, data_dir: &Path) -> SandboxEnv {
        SandboxEnv::new(
            &ProductPaths {
                program_dir: self.dir.path(),
                runtime_dir: &self.runtime,
                data_dir,
                key_dir: self.keys.path(),
            },
            SandboxConfig {
                min_level: SandboxLevel::L0,
                workers: 1,
                memory_mb: 512,
                timeout_secs: 60,
                max_output_mb: 16,
            },
        )
    }
}

/// 一个带 YARA 规则的测试包：（规则 ID，标签，源码）。
fn pack_text(id: &str, version: &str, rules: &[(&str, &str, &str)]) -> String {
    let mut text = format!(
        "format_version = 1\nid = \"{id}\"\nname = \"YARA 分类测试规则\"\nversion = \"{version}\"\n\n"
    );
    for (rule_id, tags, source) in rules {
        text.push_str(&format!(
            "[[rules]]\nid = \"{rule_id}\"\nname = \"YARA {rule_id}\"\ncategory = \"classification\"\nseverity = \"info\"\ntags = [\"{tags}\"]\n[rules.matcher]\ntype = \"yara\"\nsource = '''\n{source}'''\n\n"
        ));
    }
    text
}

/// 样本里虚构的令牌（第二条规则按它命中）。
const TOKEN: &str = "ACME-SECRET-TOKEN-0001";
/// 样本内容：PDF 魔数开头，带令牌。
const SAMPLE: &[u8] = b"%PDF-1.4 sample with a fictional token ACME-SECRET-TOKEN-0001 inside\n";
/// 另一份样本：只有 PDF 魔数。
const OTHER: &[u8] = b"%PDF-1.7 another one\n";

/// 命中样本的两条规则：按魔数、按虚构的字符串；第三条永不命中。
fn good_rules() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (
            "pdf_magic",
            "file/pdf",
            "rule pdf_magic { strings: $m = \"%PDF-\" condition: $m at 0 }\n",
        ),
        (
            "token",
            "secret/token",
            "rule token { strings: $t = \"ACME-SECRET-TOKEN-0001\" condition: $t }\n",
        ),
        (
            "never",
            "never/flag",
            "rule never { strings: $n = \"zz-never-present-qq\" condition: $n }\n",
        ),
    ]
}

/// 第二版：按令牌的规则改成永不命中的字符串（其余不变）。
fn second_version_rules() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (
            "pdf_magic",
            "file/pdf",
            "rule pdf_magic { strings: $m = \"%PDF-\" condition: $m at 0 }\n",
        ),
        (
            "token",
            "secret/token",
            "rule token { strings: $t = \"ZZ-NOT-PRESENT-0002\" condition: $t }\n",
        ),
        (
            "never",
            "never/flag",
            "rule never { strings: $n = \"zz-never-present-qq\" condition: $n }\n",
        ),
    ]
}

/// 编译不过的包：一条正常的规则，一条有语法错误的（第二行的右括号）。
fn broken_pack() -> String {
    pack_text(
        "example.yara-broken",
        "1.0.0",
        &[
            (
                "pdf_magic",
                "file/pdf",
                "rule pdf_magic { strings: $m = \"%PDF-\" condition: $m at 0 }\n",
            ),
            (
                "broken",
                "broken/flag",
                "rule broken {\n  condition: (\n}\n",
            ),
        ],
    )
}

const PACK_ID: &str = "example.yara-e2e";
const PARSE_OP: &str = "op-parse-test";

/// 一次抽取运行的请求。
fn request(install: &Install, data_dir: &Path, max_mb: u32) -> ExtractRequest {
    ExtractRequest {
        trigger: ExtractTrigger::Manual,
        scope: ExtractScope::Queued,
        threads: 1,
        doc_timeout: std::time::Duration::from_secs(60),
        max_mentions: 200_000,
        interrupt: None,
        yara_max_mb: max_mb,
        sandbox: Some(install.env(data_dir)),
    }
}

/// 把样本登记为导入的文件（`/资料/<名字>`，解析任务由这一步入队），返回（文档 ID，明文 SHA-256 的十六进制）。
fn import_sample(
    session: &crate::modules::project::ProjectSession,
    name: &str,
    bytes: &[u8],
) -> (String, String) {
    use crate::modules::ingest::{
        ContentContext, FileOrigin, ProvenanceKind, file_item_ids, prepare_bytes, record_content,
    };
    use clairmap_contracts::ingest::DuplicatePolicy;
    const BATCH: &str = "0190aaaa-0000-7000-8000-0000000000e2";
    let abs = format!("/资料/{name}");
    let prepared = prepare_bytes(session, bytes).expect("准备");
    let ids = crate::modules::ingest::test_support::ids_of(session);
    let item = file_item_ids(&ids, BATCH, abs.as_bytes()).expect("ID");
    crate::modules::ingest::test_support::write_tx(session, |tx| {
        record_content(
            tx,
            &prepared,
            &ContentContext {
                on_duplicate: DuplicatePolicy::Append,
                source: None,
                kind: ProvenanceKind::File {
                    batch_id: BATCH,
                    ordinal: 0,
                    origin: FileOrigin {
                        provenance_id: &item.provenance_id,
                        method: clairmap_contracts::ingest::codes::method::FILE,
                        parent_document_id: None,
                        relation: None,
                        abs_path: &abs,
                        path_raw: None,
                        rel_path: None,
                        file_name: name,
                        size: Some(prepared.size),
                        modified_ms: None,
                        created_ms: None,
                        zone_raw: None,
                        origin_url: None,
                        referrer_url: None,
                        zone_id: None,
                    },
                },
            },
        )
    });
    (prepared.document_id, hex_lower(&prepared.sha256))
}

/// 给文档写一代 IR（一块段落，文本就是样本的内容）并结束登记时入队的解析任务；解析提交时排抽取任务。
fn commit_ir(
    session: &crate::modules::project::ProjectSession,
    document_id: &str,
    sha256: &str,
    size: u64,
    text: &str,
) {
    let locator = Locator {
        line_start: Some(1),
        line_end: Some(1),
        ..Locator::default()
    };
    let block = AcceptedBlock {
        index: 0,
        id: block_id(sha256, "clairmap.text@1", &locator_jcs(&locator), 0),
        parent: None,
        kind: BlockKind::Paragraph,
        text: text.to_string(),
        locator,
        hidden: None,
        origin: TextOrigin::Native,
        confidence: None,
    };
    let mut ir = StagedIr {
        head: AcceptedHead {
            markdown_tables: None,
            sha256: sha256.to_string(),
            size,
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
        blocks: StagedBlocks::Memory(vec![block]),
        children: Vec::new(),
        external_refs: Vec::new(),
    };
    crate::modules::ingest::test_support::write_tx(session, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, document_id, 0)?;
        let claimed =
            jobs::claim_next_excluding(tx, PARSE_OP, &[JobKind::Parse], &BTreeSet::new(), &[])?
                .expect("登记时入队的解析任务");
        let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        parse::commit_staged(tx, &claimed, &outcome, &mut ir)
    });
}

/// 一份文档的标签：（标签，来源，规则，墓碑）。
fn tags_of(
    session: &crate::modules::project::ProjectSession,
    document_id: &str,
) -> Vec<(String, String, String, bool)> {
    session
        .db
        .read(|view| {
            view.query_all(
                "SELECT tag, source, rule, deleted FROM ext_doc_tag WHERE document_id = ?1 ORDER BY tag",
                &[Param::from(document_id)],
                |row| {
                    Ok((
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_text(2)?,
                        row.get_i64(3)? != 0,
                    ))
                },
            )
        })
        .expect("读标签")
}

/// 生效（没打墓碑）的 YARA 标签。
fn live_yara_tags(
    session: &crate::modules::project::ProjectSession,
    document_id: &str,
) -> Vec<String> {
    tags_of(session, document_id)
        .into_iter()
        .filter(|(_, source, _, deleted)| source == "yara" && !deleted)
        .map(|(tag, _, _, _)| tag)
        .collect()
}

/// `ext_doc_state` 的分类四列：（摘要，分类对应的解析代次，`classified_hlc` 是否非空，跳过原因）。
fn classification_of(
    session: &crate::modules::project::ProjectSession,
    document_id: &str,
) -> (Option<String>, Option<i64>, bool, Option<String>) {
    session
        .db
        .read(|view| {
            view.query_opt(
                "SELECT yara_digest, classify_generation, classified_hlc IS NOT NULL, classify_skipped \
                 FROM ext_doc_state WHERE document_id = ?1",
                &[Param::from(document_id)],
                |row| {
                    Ok((
                        row.get_opt_text(0)?,
                        row.get_opt_i64(1)?,
                        row.get_i64(2)? != 0,
                        row.get_opt_text(3)?,
                    ))
                },
            )
        })
        .expect("读分类状态")
        .expect("有状态行")
}

/// 某种任务的行：（文档 ID，状态，尝试次数，原因）。
fn tasks(
    session: &crate::modules::project::ProjectSession,
    kind: JobKind,
) -> Vec<(String, String, i64, Option<String>)> {
    session
        .db
        .read(|view| jobs::tasks_for_tests(view, kind))
        .expect("任务")
        .into_iter()
        .map(|(subject, state, attempts, class, _)| (subject, state, attempts, class))
        .collect()
}

/// 文档的分类尝试的实际等级与缺失项（`sandbox_level`、`missing` 列），按序号。
fn classify_levels(
    session: &crate::modules::project::ProjectSession,
    document_id: &str,
) -> Vec<jobs::AttemptLevelForTests> {
    session
        .db
        .read(|view| jobs::attempt_levels_for_tests(view, document_id, JobKind::Classify))
        .expect("读尝试记录")
}

/// 当前规则集的 YARA 摘要（64 位十六进制）。
fn yara_digest_of(project: &TestProject) -> String {
    let active = project
        .session
        .db
        .read(|project_view| {
            Ok(project
                .runtime
                .global
                .read(|global| active_ruleset(global, Some(project_view))))
        })
        .expect("读")
        .expect("全局库");
    hex_lower(&active.ruleset.yara_digest().expect("有 YARA 规则"))
}

/// 导入测试包（经 `import_pack`，带沙箱环境：YARA 规则真的在 worker 里编译检查）。
fn import_rules(
    project: &TestProject,
    install: &Install,
    text: &str,
) -> clairmap_contracts::rule_cmd::RuleImportResult {
    let env = install.env(&project.env.data_dir());
    import_pack(&project.runtime.global, Via::Cli, text, Some(&env)).expect("导入规则包")
}

fn summary_of(classify: Option<ClassifySummary>) -> ClassifySummary {
    classify.expect("做了分类")
}

fn tag(tag: &str, rule: &str, deleted: bool) -> (String, String, String, bool) {
    (
        tag.to_string(),
        "yara".to_string(),
        format!("{PACK_ID}/{rule}"),
        deleted,
    )
}

/// 端到端：导入带 YARA 规则的测试包 → 登记样本 → 写 IR → 抽取（抽取提交时排分类）→ 真实 worker 分类 →
/// `ext_doc_tag` 有 `source = 'yara'` 的标签（规则包里声明的标签，不读 YARA 源码里的 tag），`doc show` 看得到；
/// 尝试记录记分类器 `clairmap.yara`（LOG-005）。
// REQ: EXT-003、LOG-005
#[test]
fn ext_003_yara_sample_rule_tags_document() {
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let session = &project.session;
    let install = Install::new(&exe);
    let data_dir = project.env.data_dir();
    let result = import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
    );
    assert!(result.pack.enabled, "{:?}", result.report);
    assert!(
        result.report.errors.is_empty(),
        "YARA 规则编译检查没有错误：{:?}",
        result.report.errors
    );
    assert!(
        result
            .report
            .warnings
            .iter()
            .any(|issue| issue.code == PackIssueCode::MissingSamples)
    );

    let (document_id, sha256) = import_sample(session, "sample.txt", SAMPLE);
    commit_ir(
        session,
        &document_id,
        &sha256,
        SAMPLE.len() as u64,
        "sample with a token",
    );
    let summary = crate::modules::extract::run_extract(
        session,
        &project.runtime.global,
        &request(&install, &data_dir, 16),
        None,
    )
    .expect("抽取");
    assert_eq!((summary.done, summary.failed), (1, 0));
    let classify = summary_of(summary.classify);
    assert_eq!(
        classify,
        ClassifySummary {
            documents: 1,
            done: 1,
            failed: 0,
            skipped_size: 0,
            engine_available: true,
            rules_too_large: false,
        }
    );
    // 标签：规则包里声明的两个（魔数与令牌各命中一条），来源 yara，规则引用是 `<包 ID>/<规则 ID>`；不读 YARA 源码里的 tag。
    assert_eq!(
        tags_of(session, &document_id),
        [
            tag("file/pdf", "pdf_magic", false),
            tag("secret/token", "token", false)
        ]
    );
    let (digest, generation, classified, skipped) = classification_of(session, &document_id);
    assert_eq!(digest.as_deref(), Some(yara_digest_of(&project).as_str()));
    assert_eq!(generation, Some(0));
    assert!(classified && skipped.is_none());
    // 任务与尝试（LOG-005）：分类任务 done，尝试记分类器 `clairmap.yara@1` 与耗时。
    assert_eq!(
        tasks(session, JobKind::Classify),
        [(document_id.clone(), "done".to_string(), 1, None)]
    );
    let attempts = session
        .db
        .read(|view| jobs::attempt_parsers_for_tests(view, &document_id, JobKind::Classify))
        .expect("尝试记录");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].0, 1);
    assert_eq!(
        (attempts[0].1.as_deref(), attempts[0].2.as_deref()),
        (Some("clairmap.yara"), Some("1"))
    );
    assert!(attempts[0].3.is_some(), "记了耗时");
    // `yara` 种类与其他种类一样锁死运行：尝试记录带实际等级（报告实测值）。
    let levels = classify_levels(session, &document_id);
    assert_eq!(levels.len(), 1);
    assert!(
        levels[0]
            .0
            .as_deref()
            .is_some_and(|level| level.starts_with('L')),
        "{levels:?}"
    );
    eprintln!("yara 种类的实际等级：{:?}", levels[0]);
    // `doc show` 的抽取一节：标签与“已分类”。
    let shown = session
        .db
        .read(|view| document_extraction(view, &document_id))
        .expect("读")
        .expect("有抽取一节");
    assert_eq!(shown.tags, ["file/pdf", "secret/token"]);
    assert!(shown.classified);
    // 命令层的 `doc show` 也看得到。
    let reply = project
        .env
        .engine()
        .run_command("doc.show", json!({ "document": document_id }))
        .expect("doc show");
    assert!(reply.error.is_none(), "{:?}", reply.error);
    assert_eq!(
        reply.data["extraction"]["tags"],
        json!(["file/pdf", "secret/token"])
    );
    assert_eq!(reply.data["extraction"]["classified"], json!(true));
    // 审计：extract 的 done 事件带分类的计数，不含规则源码与文档内容。
    let events = crate::modules::audit::list_events(&session.db).expect("事件");
    let done = events
        .iter()
        .find(|event| {
            event.action == "extract" && event.detail.as_ref().is_some_and(|d| d["phase"] == "done")
        })
        .expect("done 事件");
    let detail = done.detail.clone().expect("detail");
    assert_eq!(detail["classify_documents"], 1);
    assert_eq!(detail["classify_done"], 1);
    assert_eq!(detail["classify_failed"], 0);
    assert_eq!(detail["classify_skipped_size"], 0);
    assert_eq!(detail["classify_engine_available"], true);
}

/// 改规则只排 `classify`，不排 `parse`、`extract`：换一版规则包后 `extract run --stale` 重抽取，分类跟着重做；
/// 不再命中的旧 `yara` 标签打墓碑，之后再命中则复活；规则停用后已有的 `yara` 标签不动。
// REQ: EXT-003
#[test]
fn ext_003_yara_rule_change_reclassifies_without_reparse() {
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let session = &project.session;
    let install = Install::new(&exe);
    let data_dir = project.env.data_dir();
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
    );
    let (document_id, sha256) = import_sample(session, "sample.txt", SAMPLE);
    commit_ir(
        session,
        &document_id,
        &sha256,
        SAMPLE.len() as u64,
        "sample",
    );
    let first = crate::modules::extract::run_extract(
        session,
        &project.runtime.global,
        &request(&install, &data_dir, 16),
        None,
    )
    .expect("抽取");
    let first_digest = yara_digest_of(&project);
    assert_eq!(summary_of(first.classify).done, 1);
    assert_eq!(
        live_yara_tags(session, &document_id),
        ["file/pdf", "secret/token"]
    );
    let parse_tasks = tasks(session, JobKind::Parse);
    assert_eq!(parse_tasks.len(), 1);

    // 换一版规则包：令牌规则不再命中。
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "2.0.0", &second_version_rules()),
    );
    let second_digest = yara_digest_of(&project);
    assert_ne!(first_digest, second_digest);
    let mut stale = request(&install, &data_dir, 16);
    stale.scope = ExtractScope::Stale;
    let second =
        crate::modules::extract::run_extract(session, &project.runtime.global, &stale, None)
            .expect("重抽取");
    assert_eq!(
        (second.done, second.ruleset != first.ruleset),
        (1, true),
        "规则集指纹变了，文档按旧指纹重抽取"
    );
    assert_eq!(summary_of(second.classify).done, 1);
    assert_eq!(tasks(session, JobKind::Parse), parse_tasks, "没有重排解析");
    assert_eq!(
        tasks(session, JobKind::Extract).len(),
        2,
        "重抽取排了新代次的抽取任务"
    );
    assert_eq!(
        tasks(session, JobKind::Classify).len(),
        2,
        "重抽取后排了新代次的分类任务"
    );
    assert_eq!(
        tags_of(session, &document_id),
        [
            tag("file/pdf", "pdf_magic", false),
            tag("secret/token", "token", true)
        ],
        "不再命中的旧标签打墓碑，仍命中的不动"
    );
    assert_eq!(
        classification_of(session, &document_id).0.as_deref(),
        Some(second_digest.as_str())
    );
    let shown = session
        .db
        .read(|view| document_extraction(view, &document_id))
        .expect("读")
        .expect("有抽取一节");
    assert_eq!(shown.tags, ["file/pdf"], "墓碑不算");

    // 换回第一版：墓碑复活。
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
    );
    let third =
        crate::modules::extract::run_extract(session, &project.runtime.global, &stale, None)
            .expect("重抽取");
    assert_eq!(summary_of(third.classify).done, 1);
    assert_eq!(
        live_yara_tags(session, &document_id),
        ["file/pdf", "secret/token"]
    );
    assert_eq!(tags_of(session, &document_id).len(), 2, "复活不另建行");

    // 停用规则包：没有启用的 YARA 规则，不排分类、不做分类；已有的 `yara` 标签保留（上次分类的结果仍是事实）。
    rule_toggle(&project.runtime.global, Via::Cli, PACK_ID, false, None).expect("停用");
    let fourth =
        crate::modules::extract::run_extract(session, &project.runtime.global, &stale, None)
            .expect("重抽取");
    assert!(fourth.classify.is_none(), "没有 YARA 规则时不做分类");
    assert_eq!(
        tasks(session, JobKind::Classify).len(),
        3,
        "没有排新的分类任务"
    );
    assert_eq!(
        tasks(session, JobKind::Parse),
        parse_tasks,
        "始终没有重排解析"
    );
    assert_eq!(
        live_yara_tags(session, &document_id),
        ["file/pdf", "secret/token"]
    );
}

/// 不再命中的 `yara` 标签打墓碑：同一行（标签 ID 不变）`deleted = 1`、带修改时间，`doc show` 不再列出；规则重新命中时
/// 这一行复活，不另建行。
// REQ: EXT-003
#[test]
fn ext_003_yara_tags_tombstoned_when_no_longer_hit() {
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let session = &project.session;
    let install = Install::new(&exe);
    let data_dir = project.env.data_dir();
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
    );
    let (document_id, sha256) = import_sample(session, "sample.txt", SAMPLE);
    commit_ir(
        session,
        &document_id,
        &sha256,
        SAMPLE.len() as u64,
        "sample",
    );
    run_extract(session, &project, &install, &data_dir, false);
    let first = tag_rows(session, &document_id);
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(
        first.iter().all(|(_, _, _, deleted, _)| !deleted),
        "{first:?}"
    );

    // 第二版：令牌规则不再命中。
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "2.0.0", &second_version_rules()),
    );
    run_extract(session, &project, &install, &data_dir, true);
    let second = tag_rows(session, &document_id);
    assert_eq!(second.len(), 2, "打墓碑不删行：{second:?}");
    let (token_before, token_after) = (
        first
            .iter()
            .find(|row| row.1 == "secret/token")
            .expect("有"),
        second
            .iter()
            .find(|row| row.1 == "secret/token")
            .expect("有"),
    );
    assert_eq!(token_before.0, token_after.0, "标签 ID 不变");
    assert!(token_after.3, "打墓碑");
    assert!(token_after.4.is_some(), "带修改时间");
    // 仍命中的不打墓碑；包版本从 1.0.0 换成 2.0.0，所以它的行照 `write_tags` 的规矩更新版本号与修改时间。
    let pdf_after = second.iter().find(|row| row.1 == "file/pdf").expect("有");
    assert!(!pdf_after.3, "仍命中的不打墓碑：{pdf_after:?}");
    let shown = session
        .db
        .read(|view| document_extraction(view, &document_id))
        .expect("读")
        .expect("有抽取一节");
    assert_eq!(shown.tags, ["file/pdf"], "墓碑不算");

    // 换回第一版：同一行复活。
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
    );
    run_extract(session, &project, &install, &data_dir, true);
    let third = tag_rows(session, &document_id);
    assert_eq!(third.len(), 2, "{third:?}");
    let token_revived = third
        .iter()
        .find(|row| row.1 == "secret/token")
        .expect("有");
    assert_eq!(token_revived.0, token_before.0, "复活不另建行");
    assert!(!token_revived.3, "{third:?}");
}

fn run_extract(
    session: &crate::modules::project::ProjectSession,
    project: &TestProject,
    install: &Install,
    data_dir: &std::path::Path,
    stale: bool,
) -> ClassifySummary {
    let mut request = request(install, data_dir, 16);
    request.scope = if stale {
        ExtractScope::Stale
    } else {
        ExtractScope::Queued
    };
    let summary =
        crate::modules::extract::run_extract(session, &project.runtime.global, &request, None)
            .expect("抽取");
    summary_of(summary.classify)
}

/// `ext_doc_tag` 的行：（标签 ID，标签，规则，是否墓碑，修改时间）。
fn tag_rows(
    session: &crate::modules::project::ProjectSession,
    document_id: &str,
) -> Vec<(String, String, String, bool, Option<i64>)> {
    session
        .db
        .read(|view| {
            view.query_all(
                "SELECT tag_id, tag, rule, deleted, updated_hlc FROM ext_doc_tag \
                 WHERE document_id = ?1 ORDER BY tag",
                &[Param::from(document_id)],
                |row| {
                    Ok((
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_text(2)?,
                        row.get_i64(3)? != 0,
                        row.get_opt_i64(4)?,
                    ))
                },
            )
        })
        .expect("读标签")
}

/// 输入超过 `extract.yara_max_mb` 的文档不启动 worker：任务记完成、`classify_skipped = 'size'`、计入 `skipped_size`；
/// 之后上限放宽、再抽取时重新分类。
// REQ: EXT-003
#[test]
fn ext_003_yara_skips_oversized_documents() {
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let session = &project.session;
    let install = Install::new(&exe);
    let data_dir = project.env.data_dir();
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
    );
    let (document_id, sha256) = import_sample(session, "big.txt", SAMPLE);
    commit_ir(
        session,
        &document_id,
        &sha256,
        SAMPLE.len() as u64,
        "sample",
    );
    let first = crate::modules::extract::run_extract(
        session,
        &project.runtime.global,
        &request(&install, &data_dir, 0),
        None,
    )
    .expect("抽取");
    assert_eq!(
        summary_of(first.classify),
        ClassifySummary {
            documents: 1,
            done: 0,
            failed: 0,
            skipped_size: 1,
            engine_available: true,
            rules_too_large: false,
        }
    );
    let (digest, generation, classified, skipped) = classification_of(session, &document_id);
    assert_eq!(digest, None, "没分类，摘要照抄上一次的（空）");
    assert_eq!(generation, Some(0));
    assert!(classified);
    assert_eq!(skipped.as_deref(), Some("size"));
    assert!(tags_of(session, &document_id).is_empty(), "没有打任何标签");
    assert_eq!(
        tasks(session, JobKind::Classify),
        [(document_id.clone(), "done".to_string(), 1, None)]
    );
    let events = crate::modules::audit::list_events(&session.db).expect("事件");
    let done = events
        .iter()
        .find(|event| {
            event.action == "extract" && event.detail.as_ref().is_some_and(|d| d["phase"] == "done")
        })
        .expect("done 事件");
    assert_eq!(
        done.detail.as_ref().expect("detail")["classify_skipped_size"],
        1
    );

    // 上限放宽后只排这一份文档：上次因大小跳过，重新分类，标签写上。
    let mut again = request(&install, &data_dir, 16);
    again.scope = ExtractScope::Document(document_id.clone());
    let second =
        crate::modules::extract::run_extract(session, &project.runtime.global, &again, None)
            .expect("抽取");
    assert_eq!(summary_of(second.classify).skipped_size, 0);
    assert_eq!(summary_of(second.classify).done, 1);
    assert_eq!(
        live_yara_tags(session, &document_id),
        ["file/pdf", "secret/token"]
    );
    let (_, _, _, skipped) = classification_of(session, &document_id);
    assert!(skipped.is_none(), "清空跳过原因");
}

/// 规则集里有编译不过的 YARA 规则：第一个分类任务以 `yara_compile` 失败，本轮不再认领，剩余任务留在队列；
/// 计数照实，没有任何标签写入；尝试与任务上的原因只是代码。
// REQ: EXT-003
#[test]
fn ext_003_yara_compile_failure_stops_classify_run() {
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let session = &project.session;
    let install = Install::new(&exe);
    let data_dir = project.env.data_dir();
    // 直接放进全局库（不经 `import_pack`：它会把编译不过的包停用）。
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
    );
    crate::modules::extract::set_pack_source_for_test(
        &project.runtime.global,
        PACK_ID,
        &broken_pack_with_id(PACK_ID),
    )
    .expect("换入编译不过的包");
    let (first_doc, first_sha) = import_sample(session, "a.txt", SAMPLE);
    let (second_doc, second_sha) = import_sample(session, "b.txt", OTHER);
    commit_ir(session, &first_doc, &first_sha, SAMPLE.len() as u64, "a");
    commit_ir(session, &second_doc, &second_sha, OTHER.len() as u64, "b");
    let summary = crate::modules::extract::run_extract(
        session,
        &project.runtime.global,
        &request(&install, &data_dir, 16),
        None,
    )
    .expect("抽取");
    assert_eq!(summary.done, 2);
    let classify = summary_of(summary.classify);
    assert_eq!(
        classify,
        ClassifySummary {
            documents: 1,
            done: 0,
            failed: 1,
            skipped_size: 0,
            engine_available: true,
            rules_too_large: false,
        }
    );
    let mut classify_tasks = tasks(session, JobKind::Classify);
    classify_tasks.sort();
    assert_eq!(classify_tasks.len(), 2);
    let failed = classify_tasks
        .iter()
        .find(|(_, state, _, _)| state == "failed")
        .expect("一个失败");
    assert_eq!(failed.2, 1, "不重试");
    assert_eq!(failed.3.as_deref(), Some("yara_compile"));
    let queued = classify_tasks
        .iter()
        .find(|(_, state, _, _)| state == "queued")
        .expect("其余的留在队列");
    assert_eq!((queued.2, queued.3.as_deref()), (0, None));
    assert!(tags_of(session, &first_doc).is_empty() && tags_of(session, &second_doc).is_empty());
    assert_eq!(classification_of(session, &first_doc).0, None);
    assert_eq!(classification_of(session, &second_doc).0, None);
    let events = crate::modules::audit::list_events(&session.db).expect("事件");
    let done = events
        .iter()
        .find(|event| {
            event.action == "extract" && event.detail.as_ref().is_some_and(|d| d["phase"] == "done")
        })
        .expect("done 事件");
    let detail = done.detail.clone().expect("detail");
    assert_eq!(detail["classify_documents"], 1);
    assert_eq!(detail["classify_failed"], 1);
    assert_eq!(detail["classify_engine_available"], true);
}

/// `broken_pack` 的包 ID 换成给定的。
fn broken_pack_with_id(id: &str) -> String {
    pack_text(
        id,
        "1.0.0",
        &[
            (
                "pdf_magic",
                "file/pdf",
                "rule pdf_magic { strings: $m = \"%PDF-\" condition: $m at 0 }\n",
            ),
            (
                "broken",
                "broken/flag",
                "rule broken {\n  condition: (\n}\n",
            ),
        ],
    )
}

/// `rule check` 对包里的 YARA 规则做编译检查：错误带规则 ID 与行号（没有文字）；正则串里不带上界的重复是告警；
/// 没有沙箱环境时是 `YaraEngineUnavailable` 告警。
// REQ: EXT-003
#[test]
fn ext_003_rule_check_reports_yara_compile_errors_by_line() {
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let install = Install::new(&exe);
    let env = install.env(&project.env.data_dir());
    let report = check_pack(&broken_pack(), Some(&env));
    assert!(!report.ok, "{report:?}");
    assert_eq!(
        report.errors,
        vec![PackIssue {
            code: PackIssueCode::YaraCompile,
            rule: Some("broken".to_string()),
            field: None,
            line: Some(3),
        }]
    );
    // 好的包：没有错误，编译检查也没有告警。
    let report = check_pack(&pack_text(PACK_ID, "1.0.0", &good_rules()), Some(&env));
    assert!(report.ok && report.errors.is_empty(), "{report:?}");
    assert!(
        !report
            .warnings
            .iter()
            .any(|issue| issue.code == PackIssueCode::YaraEngineUnavailable)
    );
    // 正则串里不带上界的重复：告警，带规则 ID 与行号（裁决 V1）。
    let report = check_pack(
        &pack_text(
            "example.yara-greedy",
            "1.0.0",
            &[(
                "greedy",
                "greedy/flag",
                "rule greedy {\n  strings:\n    $r = /(.*a){20}/\n  condition: $r\n}\n",
            )],
        ),
        Some(&env),
    );
    assert!(report.ok, "{report:?}");
    assert!(
        report.warnings.contains(&PackIssue {
            code: PackIssueCode::RegexUnboundedRepeat,
            rule: Some("greedy".to_string()),
            field: Some("matcher.source".to_string()),
            line: Some(3),
        }),
        "{:?}",
        report.warnings
    );
    // 没有沙箱环境：做不成编译检查，只是告警，不影响 ok（规则没有样例的 MissingSamples 告警照常有）。
    let report: RuleCheckReport = check_pack(&broken_pack(), None);
    assert!(report.ok, "{report:?}");
    let engine: Vec<PackIssue> = report
        .warnings
        .iter()
        .filter(|issue| issue.code == PackIssueCode::YaraEngineUnavailable)
        .cloned()
        .collect();
    assert_eq!(
        engine,
        vec![PackIssue {
            code: PackIssueCode::YaraEngineUnavailable,
            rule: None,
            field: None,
            line: None,
        }]
    );
}

/// 带 YARA 编译错误的包可以导入（停用），整包与单条规则都不能启用；停用照常。
// REQ: EXT-003
#[test]
fn ext_003_pack_with_yara_compile_error_cannot_be_enabled() {
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let install = Install::new(&exe);
    let env = install.env(&project.env.data_dir());
    let global = &project.runtime.global;
    let result = import_rules(&project, &install, &broken_pack());
    assert!(!result.pack.enabled, "编译不过的包导入后停用");
    assert_eq!(result.pack.enabled_rules, 0);
    assert!(
        result
            .report
            .errors
            .iter()
            .any(|issue| issue.code == PackIssueCode::YaraCompile)
    );
    let listed = global
        .read(|view| Ok::<_, crate::infra::db::SqlError>(rule_list(view, &Default::default())))
        .expect("读")
        .expect("列表");
    assert!(
        listed
            .packs
            .iter()
            .any(|pack| pack.id == "example.yara-broken" && !pack.enabled),
        "{listed:?}"
    );
    assert!(matches!(
        rule_toggle(global, Via::Cli, "example.yara-broken", true, Some(&env)),
        Err(RuleAdminError::YaraCompileFailed)
    ));
    assert!(matches!(
        rule_toggle(
            global,
            Via::Cli,
            "example.yara-broken/broken",
            true,
            Some(&env)
        ),
        Err(RuleAdminError::YaraCompileFailed)
    ));
    rule_toggle(global, Via::Cli, "example.yara-broken", false, Some(&env)).expect("停用照常");
    // 编译得过的单条规则可以单独启用（包仍停用）。
    rule_toggle(
        global,
        Via::Cli,
        "example.yara-broken/pdf_magic",
        true,
        Some(&env),
    )
    .expect("好的规则可以启用");
    // 修好之后重新导入：启用。
    let fixed = pack_text(
        "example.yara-broken",
        "1.1.0",
        &[(
            "pdf_magic",
            "file/pdf",
            "rule pdf_magic { strings: $m = \"%PDF-\" condition: $m at 0 }\n",
        )],
    );
    let result = import_rules(&project, &install, &fixed);
    assert!(result.pack.enabled, "{:?}", result.report);
    // 没有沙箱环境时启用不做编译检查（能提醒就不拒绝）：停用后能再启用。
    rule_toggle(global, Via::Cli, "example.yara-broken", false, None).expect("停用");
    rule_toggle(global, Via::Cli, "example.yara-broken", true, None)
        .expect("没有沙箱环境时照常启用");
}

/// 日志、审计与错误里没有规则源码、引擎的错误文字与文档内容（LOG-004、SEC-006）：抽取的事件、分类的尝试与任务、
/// 规则管理的错误都只有代码、计数与枚举。
// REQ: LOG-004
#[test]
fn log_004_classify_errors_carry_no_rule_source() {
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let session = &project.session;
    let install = Install::new(&exe);
    let data_dir = project.env.data_dir();
    let env = install.env(&data_dir);
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
    );
    crate::modules::extract::set_pack_source_for_test(
        &project.runtime.global,
        PACK_ID,
        &broken_pack_with_id(PACK_ID),
    )
    .expect("换入编译不过的包");
    let (document_id, sha256) = import_sample(session, "sample.txt", SAMPLE);
    commit_ir(
        session,
        &document_id,
        &sha256,
        SAMPLE.len() as u64,
        "sample",
    );
    let summary = crate::modules::extract::run_extract(
        session,
        &project.runtime.global,
        &request(&install, &data_dir, 16),
        None,
    )
    .expect("抽取");
    // 审计事件、结果数据、任务与尝试的文本里都没有令牌（规则源码与文档内容里都有它）、规则源码的片段。
    let secrets = [
        TOKEN,
        "condition:",
        "%PDF-",
        "zz-never-present-qq",
        "rule broken",
    ];
    let events = crate::modules::audit::list_events(&session.db).expect("事件");
    let text = format!("{events:?}");
    for secret in secrets {
        assert!(!text.contains(secret), "审计里有 {secret:?}：{text}");
    }
    let text = serde_json::to_string(&summary).expect("序列化");
    for secret in secrets {
        assert!(!text.contains(secret), "结果里有 {secret:?}");
    }
    let text = session
        .db
        .read(|view| {
            Ok::<_, crate::infra::db::SqlError>((
                jobs::tasks_for_tests(view, JobKind::Classify)?,
                jobs::attempts_for_tests(view, &document_id)?,
            ))
        })
        .expect("读");
    let text = format!("{text:?}");
    for secret in secrets {
        assert!(!text.contains(secret), "任务与尝试里有 {secret:?}");
    }
    // 规则管理的错误与检查报告：只有类别与位置。
    let error = rule_toggle(
        &project.runtime.global,
        Via::Cli,
        PACK_ID,
        false,
        Some(&env),
    )
    .and_then(|_| rule_toggle(&project.runtime.global, Via::Cli, PACK_ID, true, Some(&env)))
    .expect_err("编译不过，不能启用");
    let text = error.to_string();
    assert_eq!(text, RuleAdminError::YaraCompileFailed.to_string());
    for secret in secrets {
        assert!(!text.contains(secret) && !format!("{error:?}").contains(secret));
    }
    let report = check_pack(&broken_pack_with_id(PACK_ID), Some(&env));
    let text = serde_json::to_string(&report).expect("序列化");
    assert!(text.contains("yara_compile"), "有编译错误的代码");
    for secret in secrets {
        assert!(!text.contains(secret), "检查报告里有 {secret:?}");
    }
    // 核心发给 worker 的任务上下文：`Debug` 只输出条数。
    let task = YaraTask {
        ruleset_digest: "0".repeat(64),
        sources: vec![YaraSource {
            index: 0,
            source: format!("rule x {{ strings: $t = \"{TOKEN}\" condition: $t }}"),
        }],
        compile_only: false,
    };
    let limits = classify_limits(0, 16);
    let ctx = TaskContext {
        task_id: "01900000-0000-7000-8000-000000000000",
        input_sha256: [0; 32],
        input_len: 0,
        format_hint: None,
        declared_extension: None,
        limits,
        structure: false,
        container: false,
        parsers: &[],
        passwords: &[],
        ocr: None,
        planner: None,
        yara: Some(&task),
    };
    let text = format!("{ctx:?}");
    assert!(text.contains("yara"), "{text}");
    assert!(
        !text.contains(TOKEN) && !text.contains("condition"),
        "{text}"
    );
}

/// 分类的尝试在处理链里（`doc show` 的处理链、任务与尝试记录）：种类 `classify`、解析器标识 `clairmap.yara`、版本、耗时。
// REQ: LOG-005
#[test]
fn log_005_classify_attempt_in_processing_chain() {
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let session = &project.session;
    let install = Install::new(&exe);
    let data_dir = project.env.data_dir();
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
    );
    let (document_id, sha256) = import_sample(session, "sample.txt", SAMPLE);
    commit_ir(
        session,
        &document_id,
        &sha256,
        SAMPLE.len() as u64,
        "sample",
    );
    crate::modules::extract::run_extract(
        session,
        &project.runtime.global,
        &request(&install, &data_dir, 16),
        None,
    )
    .expect("抽取");
    let (tasks, attempts) = session
        .db
        .read(|view| {
            Ok::<_, crate::infra::db::SqlError>((
                jobs::tasks_for_tests(view, JobKind::Classify)?,
                jobs::attempt_parsers_for_tests(view, &document_id, JobKind::Classify)?,
            ))
        })
        .expect("读");
    assert_eq!(tasks.len(), 1);
    assert_eq!((tasks[0].1.as_str(), tasks[0].2), ("done", 1));
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].0, 1);
    assert_eq!(attempts[0].1.as_deref(), Some("clairmap.yara"));
    assert_eq!(attempts[0].2.as_deref(), Some("1"));
    assert!(attempts[0].3.is_some());
    // `doc show` 的处理链里有分类的那一步。
    let reply = project
        .env
        .engine()
        .run_command("doc.show", json!({ "document": document_id }))
        .expect("doc show");
    assert!(reply.error.is_none(), "{:?}", reply.error);
    let text = serde_json::to_string(&reply.data).expect("序列化");
    assert!(text.contains("clairmap.yara"), "{text}");
    assert!(text.contains("classify"), "{text}");
    assert!(!text.contains(TOKEN), "处理链里没有文档内容与规则源码");
}

/// 报告用（缺省忽略）：核心进程先照 CLI 的 `main` 加固（`harden_process`，H 的必备项），再量 `yara` 种类在这台机器上的
/// 实际等级。加固是进程级且不可逆，所以只单独跑，不与别的用例同进程：
/// `cargo test -p clairmap-core sbx_006_yara_measured_level_with_hardened_core -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore = "量实测等级用，只单独跑"]
fn sbx_006_yara_measured_level_with_hardened_core() {
    let hardened = clairmap_platform::harden_process();
    assert!(hardened.all_ok(), "核心进程加固：{hardened:?}");
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let session = &project.session;
    let install = Install::new(&exe);
    let data_dir = project.env.data_dir();
    import_rules(
        &project,
        &install,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
    );
    let (document_id, sha256) = import_sample(session, "sample.txt", SAMPLE);
    commit_ir(
        session,
        &document_id,
        &sha256,
        SAMPLE.len() as u64,
        "sample with a token",
    );
    let summary = crate::modules::extract::run_extract(
        session,
        &project.runtime.global,
        &request(&install, &data_dir, 16),
        None,
    )
    .expect("抽取");
    assert_eq!(
        summary_of(summary.classify),
        ClassifySummary {
            documents: 1,
            done: 1,
            failed: 0,
            skipped_size: 0,
            engine_available: true,
            rules_too_large: false,
        }
    );
    let levels = classify_levels(session, &document_id);
    eprintln!("核心进程加固后 yara 种类的实际等级：{levels:?}");
}

// ----------------------------------------------------------------------
// 编译检查的三种“没做成”、会话失败的连续计数、没有规则时收掉任务（安全审查的修正）
// ----------------------------------------------------------------------

/// 没有沙箱环境的抽取请求。
fn request_without_sandbox() -> ExtractRequest {
    ExtractRequest {
        trigger: ExtractTrigger::Manual,
        scope: ExtractScope::Queued,
        threads: 1,
        doc_timeout: std::time::Duration::from_secs(60),
        max_mentions: 200_000,
        interrupt: None,
        yara_max_mb: 16,
        sandbox: None,
    }
}

/// 编译检查时 worker 起来了而会话失败（这里注入“任务开始后会话 panic”，与超时、超内存、异常退出走同一条路）：
/// 不是引擎不可用，按编译错误处理——检查报一条不带规则 ID 的 `YaraCompile` 错误，包可以导入但停用，整包与单条规则都
/// 不能启用。去掉故障后同一份包照常启用。
// REQ: EXT-003
#[test]
fn ext_003_yara_compile_session_failure_is_a_compile_error() {
    let Some(exe) = need_worker() else {
        return;
    };
    let project = TestProject::new();
    let install = Install::new(&exe);
    let env = install.env(&project.env.data_dir());
    let global = &project.runtime.global;
    let good = pack_text(PACK_ID, "1.0.0", &good_rules());
    super::COMPILE_FAULT.with(|fault| {
        *fault.borrow_mut() = Some(crate::infra::sandbox::worker::SessionFault::Panic);
    });
    let report = check_pack(&good, Some(&env));
    assert!(!report.ok, "{report:?}");
    assert_eq!(
        report.errors,
        vec![PackIssue {
            code: PackIssueCode::YaraCompile,
            rule: None,
            field: None,
            line: None,
        }]
    );
    assert!(
        !report
            .warnings
            .iter()
            .any(|issue| issue.code == PackIssueCode::YaraEngineUnavailable),
        "会话失败不是引擎不可用：{:?}",
        report.warnings
    );
    let result = import_pack(global, Via::Cli, &good, Some(&env)).expect("可以导入");
    assert!(!result.pack.enabled, "导入后停用");
    assert!(matches!(
        rule_toggle(global, Via::Cli, PACK_ID, true, Some(&env)),
        Err(RuleAdminError::YaraCompileFailed)
    ));
    assert!(matches!(
        rule_toggle(
            global,
            Via::Cli,
            &format!("{PACK_ID}/token"),
            true,
            Some(&env)
        ),
        Err(RuleAdminError::YaraCompileFailed)
    ));
    super::COMPILE_FAULT.with(|fault| *fault.borrow_mut() = None);
    let report = check_pack(&good, Some(&env));
    assert!(report.ok && report.errors.is_empty(), "{report:?}");
    rule_toggle(global, Via::Cli, PACK_ID, true, Some(&env)).expect("编译检查通过后可以启用");
}

/// worker 没起来（运行时目录里没有 worker）：引擎不可用，只告警，不阻止导入与启用（能提醒就不拒绝）。不需要真实的 worker。
// REQ: EXT-003
#[test]
fn ext_003_yara_engine_unavailable_when_worker_does_not_start() {
    let project = TestProject::new();
    let program = tempfile::tempdir().expect("程序目录");
    let keys = tempfile::tempdir().expect("密钥目录");
    let runtime = program.path().join(RUNTIME_SUBDIR);
    std::fs::create_dir(&runtime).expect("运行时目录");
    let data_dir = project.env.data_dir();
    let env = SandboxEnv::new(
        &ProductPaths {
            program_dir: program.path(),
            runtime_dir: &runtime,
            data_dir: &data_dir,
            key_dir: keys.path(),
        },
        SandboxConfig {
            min_level: SandboxLevel::L0,
            workers: 1,
            memory_mb: 512,
            timeout_secs: 60,
            max_output_mb: 16,
        },
    );
    let good = pack_text(PACK_ID, "1.0.0", &good_rules());
    let report = check_pack(&good, Some(&env));
    assert!(report.ok && report.errors.is_empty(), "{report:?}");
    assert!(
        report
            .warnings
            .iter()
            .any(|issue| issue.code == PackIssueCode::YaraEngineUnavailable),
        "{:?}",
        report.warnings
    );
    let result = import_pack(&project.runtime.global, Via::Cli, &good, Some(&env)).expect("导入");
    assert!(result.pack.enabled, "引擎不可用不阻止启用");
}

/// 源码清单序列化后放不进一个 `task` 帧（原始字节数合规，转义后超过单帧上限）：规则检查报 `YaraTooLarge` 错误，不起 worker、
/// 也不当作引擎不可用；同样大小的普通源码放得进（没有沙箱环境时只是引擎不可用的告警）。不需要真实的 worker。
// REQ: EXT-003
#[test]
fn ext_003_yara_rules_too_large_for_a_task_frame() {
    use clairmap_contracts::worker::{YARA_SOURCE_MAX_BYTES, YARA_TOTAL_MAX_BYTES};
    let count = YARA_TOTAL_MAX_BYTES / YARA_SOURCE_MAX_BYTES;
    let ids: Vec<String> = (0..count).map(|n| format!("r{n}")).collect();
    let control = "\u{1}".repeat(YARA_SOURCE_MAX_BYTES);
    let rules: Vec<(&str, &str)> = ids
        .iter()
        .map(|id| (id.as_str(), control.as_str()))
        .collect();
    let (errors, warnings) = check_yara_rules(&rules, None);
    assert_eq!(
        errors,
        vec![PackIssue {
            code: PackIssueCode::YaraTooLarge,
            rule: None,
            field: Some("matcher.source".to_string()),
            line: None,
        }]
    );
    assert!(
        !warnings
            .iter()
            .any(|issue| issue.code == PackIssueCode::YaraEngineUnavailable),
        "{warnings:?}"
    );
    let plain = "a".repeat(YARA_SOURCE_MAX_BYTES);
    let rules: Vec<(&str, &str)> = ids.iter().map(|id| (id.as_str(), plain.as_str())).collect();
    let (errors, warnings) = check_yara_rules(&rules, None);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        warnings
            .iter()
            .any(|issue| issue.code == PackIssueCode::YaraEngineUnavailable)
    );
}

/// 结束一个认领到的分类任务（不起 worker）：认领下一个、记进进行中的清单、按给出的原因交给 `settle`（`None` 是成功）。
fn settle_next(drain: &mut Drain<'_>, reason: Option<Reason>) {
    let op_id = drain.op.id().to_string();
    let claimed = write_retrying(drain.op, |tx| {
        jobs::claim_next_excluding(tx, &op_id, &[JobKind::Classify], &BTreeSet::new(), &[])
    })
    .expect("认领")
    .expect("有任务");
    drain
        .inflight
        .insert(claimed.task_id.clone(), (claimed.clone(), 0));
    let result = if reason.is_some() {
        AttemptResult::Failed
    } else {
        AttemptResult::Done
    };
    drain.settle(Completion {
        task_id: claimed.task_id,
        outcome: AttemptOutcome::bare(result, reason),
        staged: crate::infra::sandbox::StagedResult::empty(),
        redirect_to: None,
        net_basis: None,
        password_index: None,
        classified: None,
    });
}

/// 连续 3 份文档以会话失败（超时、超内存、输出超限、协议违规、异常退出等）结束时，本轮停止认领；中间夹一份别的结局（成功、解析失败）
/// 就重新计数。不需要真实的 worker：直接把结局交给 `settle`。
// REQ: EXT-003
#[test]
fn ext_003_classify_stops_after_consecutive_session_failures() {
    let project = TestProject::new();
    let session = &project.session;
    let request = request_without_sandbox();
    let subjects: Vec<String> = (0..10).map(|n| format!("doc-{n}")).collect();
    crate::modules::ingest::test_support::write_tx(session, |tx| {
        for subject in &subjects {
            jobs::enqueue_next(tx, JobKind::Classify, subject)?;
        }
        Ok::<_, SqlError>(())
    });
    let op = session
        .db
        .begin_op(
            crate::infra::db::OpSpec::new(
                clairmap_contracts::audit::AuditAction::Extract,
                session.via,
            )
            .target(session.id.clone())
            .exclusive(),
        )
        .expect("长操作");
    let mut drain = Drain {
        session,
        op: &op,
        request: &request,
        batch_deadline: None,
        at_least_one: false,
        rules: &[],
        digest: "",
        max_bytes: 0,
        max_output_mb: 16,
        timeout_secs: 60,
        summary: ClassifySummary::default(),
        inflight: HashMap::new(),
        stopped: false,
        broken: false,
        session_failures: 0,
    };
    // 两次会话失败、一次解析失败（清零）、两次会话失败、一次成功（清零）：都不停。
    for reason in [
        Some(Reason::Timeout),
        Some(Reason::MemoryLimit),
        Some(Reason::ParseError),
        Some(Reason::OutputLimit),
        Some(Reason::ProtocolViolation),
        None,
    ] {
        settle_next(&mut drain, reason);
        assert!(!drain.claiming_stopped(), "{reason:?} 之后不该停");
    }
    // 连续三次：停。
    settle_next(&mut drain, Some(Reason::Timeout));
    settle_next(&mut drain, Some(Reason::MemoryLimit));
    assert!(!drain.claiming_stopped());
    settle_next(&mut drain, Some(Reason::Timeout));
    assert!(drain.claiming_stopped(), "连续三次会话失败后停止认领");
    assert_eq!(drain.summary.failed, 8, "结束的九份里只有一份成功");
    // 与文档有关、或核心自己的失败不计入。
    for reason in [
        Reason::Internal,
        Reason::ParseError,
        Reason::Integrity,
        Reason::YaraCompile,
    ] {
        assert!(!is_session_failure(Some(reason)), "{reason:?}");
    }
    assert!(!is_session_failure(None));
    // worker 起来了、会话没有走到合格的结束：异常退出、Schema 不合规、沙箱违规也计入。
    for reason in [
        Reason::Crashed,
        Reason::SchemaInvalid,
        Reason::SandboxViolation,
    ] {
        assert!(is_session_failure(Some(reason)), "{reason:?}");
    }
    drop(drain);
    // 剩下的一份留在队列，等下一轮。
    let queued = tasks(session, JobKind::Classify)
        .into_iter()
        .filter(|(_, state, _, _)| state == "queued")
        .count();
    assert_eq!(queued, 1);
}

/// 连续 3 份文档以 `crashed` 等会话失败结束时同样停止认领（熔断不只认限额与协议类）；中间夹一份 `internal` 清零。
/// 不需要真实的 worker：直接把结局交给 `settle`。
// REQ: EXT-003
#[test]
fn ext_003_classify_crashed_counts_toward_the_breaker() {
    let project = TestProject::new();
    let session = &project.session;
    let request = request_without_sandbox();
    let subjects: Vec<String> = (0..10).map(|n| format!("doc-{n}")).collect();
    crate::modules::ingest::test_support::write_tx(session, |tx| {
        for subject in &subjects {
            jobs::enqueue_next(tx, JobKind::Classify, subject)?;
        }
        Ok::<_, SqlError>(())
    });
    let op = session
        .db
        .begin_op(
            crate::infra::db::OpSpec::new(
                clairmap_contracts::audit::AuditAction::Extract,
                session.via,
            )
            .target(session.id.clone())
            .exclusive(),
        )
        .expect("长操作");
    let mut drain = Drain {
        session,
        op: &op,
        request: &request,
        batch_deadline: None,
        at_least_one: false,
        rules: &[],
        digest: "",
        max_bytes: 0,
        max_output_mb: 16,
        timeout_secs: 60,
        summary: ClassifySummary::default(),
        inflight: HashMap::new(),
        stopped: false,
        broken: false,
        session_failures: 0,
    };
    // 两次异常退出、一次核心自己的失败（清零）：不停。
    for (reason, failures) in [
        (Some(Reason::Crashed), 1),
        (Some(Reason::Crashed), 2),
        (Some(Reason::Internal), 0),
    ] {
        settle_next(&mut drain, reason);
        assert!(!drain.claiming_stopped(), "{reason:?} 之后不该停");
        assert_eq!(drain.session_failures, failures);
    }
    // 连续三次：停。
    for reason in [Some(Reason::Crashed), Some(Reason::SandboxViolation)] {
        settle_next(&mut drain, reason);
        assert!(!drain.claiming_stopped(), "{reason:?} 之后不该停");
    }
    settle_next(&mut drain, Some(Reason::SchemaInvalid));
    assert!(drain.claiming_stopped(), "连续三次会话失败后停止认领");
    assert_eq!(drain.summary.failed, 6);
    drop(drain);
    // 停下之后没再认领的留在队列，等下一轮；熔断之前已结束的那几次照常记结果（见上面的计数），不因熔断回滚。
    // 不点名是哪几份：十份在同一个事务里入队，created_hlc 相同，认领顺序落到 task_id 上，与入队顺序无关；
    // crashed 的任务还会重排后再被认领，所以碰过的份数也不固定。固定的是：一共结算了 6 次，没有停在认领中的任务，
    // 至少 4 份从没被认领过、仍在队列。
    let states = tasks(session, JobKind::Classify);
    assert_eq!(states.len(), 10, "{states:?}");
    assert!(
        states
            .iter()
            .all(|(_, state, _, _)| state == "failed" || state == "queued"),
        "熔断后只剩失败与排队两种：{states:?}"
    );
    assert_eq!(
        states
            .iter()
            .map(|(_, _, attempts, _)| attempts)
            .sum::<i64>(),
        6,
        "{states:?}"
    );
    assert!(
        states
            .iter()
            .filter(|(_, state, attempts, _)| state == "queued" && *attempts == 0)
            .count()
            >= 4,
        "停下之后没再认领的留在队列：{states:?}"
    );
}

/// 没有启用的 YARA 规则时，已排的分类任务被收掉（记完成、不起 worker），文档的旧 `yara` 标签按“规则停用后标签保留”不动；
/// 抽取长操作照常收尾、记审计，之后队列里没有分类任务（自动抽取不会再因它们触发）。反例：有启用的 YARA 规则而没有沙箱
/// 环境时，任务留在队列。不需要真实的 worker。
// REQ: EXT-003
#[test]
fn ext_003_classify_tasks_retired_without_yara_rules() {
    let project = TestProject::new();
    let session = &project.session;
    let (document_id, _) = import_sample(session, "old.txt", SAMPLE);
    let rule = format!("{PACK_ID}/token");
    let tag_id = doc_tag_id(&document_id, TAG_SOURCE, &rule, "secret/token");
    crate::modules::ingest::test_support::write_tx(session, |tx| {
        store::write_yara_tags(
            tx,
            &document_id,
            &[YaraTag {
                id: &tag_id,
                tag: "secret/token",
                rule: &rule,
                pack_version: "1.0.0",
            }],
        )?;
        jobs::enqueue_next(tx, JobKind::Classify, &document_id)?;
        Ok::<_, SqlError>(())
    });
    let summary = crate::modules::extract::run_extract(
        session,
        &project.runtime.global,
        &request_without_sandbox(),
        None,
    )
    .expect("抽取");
    assert!(summary.classify.is_none(), "没有做分类");
    assert_eq!(
        tasks(session, JobKind::Classify),
        [(document_id.clone(), "done".to_string(), 1, None)]
    );
    assert_eq!(
        live_yara_tags(session, &document_id),
        ["secret/token"],
        "旧的 yara 标签保留"
    );
    let events = crate::modules::audit::list_events(&session.db).expect("事件");
    assert!(
        events.iter().any(|event| event.action == "extract"
            && event.detail.as_ref().is_some_and(|d| d["phase"] == "done")),
        "长操作照常记审计"
    );
    let queued = session
        .db
        .read(|view| jobs::queued_count_of(view, &[JobKind::Classify]))
        .expect("读");
    assert_eq!(queued, 0);

    // 反例：启用了 YARA 规则（导入时没有沙箱环境：只告警，照常启用），但抽取时没有沙箱环境——任务留在队列。
    let result = import_pack(
        &project.runtime.global,
        Via::Cli,
        &pack_text(PACK_ID, "1.0.0", &good_rules()),
        None,
    )
    .expect("导入");
    assert!(result.pack.enabled);
    crate::modules::ingest::test_support::write_tx(session, |tx| {
        jobs::enqueue_next(tx, JobKind::Classify, &document_id)?;
        Ok::<_, SqlError>(())
    });
    let summary = crate::modules::extract::run_extract(
        session,
        &project.runtime.global,
        &request_without_sandbox(),
        None,
    )
    .expect("抽取");
    assert!(summary.classify.is_none());
    let states: Vec<String> = tasks(session, JobKind::Classify)
        .into_iter()
        .map(|(_, state, _, _)| state)
        .collect();
    assert!(states.contains(&"queued".to_string()), "{states:?}");
    assert_eq!(live_yara_tags(session, &document_id), ["secret/token"]);
}
