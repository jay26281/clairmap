//! 解析命令：`parse run`、`parse status`、`parse clear-cache`、`doc reparse`，以及触发解析的命令共用的入口（ADR-0035 D55；规范 sandbox.md 第 14 节、
//! command-api.md 第 12 节）。
//!
//! # 入口
//!
//! - [`parse_batch`]：一次消费运行的命令层入口。取写会话、解析沙箱配置、借好对象存储与 ID 计算器、开作用域跑 broker
//!   （[`crate::modules::parse::run_parse`]），把 [`ParseOutcome`] 转成 [`ParseSummary`]（规范第 14.6 节的结果数据）。
//!   `import` / `note add` 的自动消费、`parse run`、`doc reparse` 都经它；差别只在 [`Trigger`] 与 [`ParseRequest::limit`]。
//! - [流水线接续](super::pipeline)：`import` / `note add` 提交之后接着消费（第 14.3 节）。**自动消费的错误策略**在第 14.3 节：
//!   `ParseError::Unavailable` / `Conflict` 只给一条提示、原命令照常成功，由 [`not_started_summary`] 把它们变成带标志的结果数据；
//!   其余失败同样只提示。
//! - [`parse_failure`]：`parse run` / `doc reparse` 的错误码：冲突 `CONFLICT`，沙箱拒绝 `SANDBOX_UNAVAILABLE`，数据库忙 `CONFLICT`，
//!   其余 `INTERNAL`（项目库完整性问题 `INTEGRITY`，归档项目 `DENIED`）。
//! - 一次性提示（[`push_run_notices`]、[`auto_failure_notice`]）：降级（列出缺失项）、沙箱挡不住的卷、有卷未能检查、自动消费没有
//!   进行（第 5.4、5.5、14.6 节；sandbox.md 第 3.8 节）。写进引擎的一次性提示队列，CLI 写 stderr；`--json` 与 MCP 的使用者
//!   从结果数据看到同样的信息。文字是固定的，只含计数、枚举、缺失项代号与产品自己的位置，不含资料的名称、路径与内容。
//! - 结束前的口令提示（[`offer_password`]，ADR-0036 D63 第 5 点）：`import`、`note add`、`parse run`、`doc reparse` 的一次
//!   消费运行之后，本次有任务进了 `blocked` 且交互钩子给了口令时，等同 `password add` 并接着消费（触发方式 `password`），直到
//!   回车跳过或不再有新的 `blocked`；几次运行的计数累加成一份结果数据。非交互的钩子不问，所以不提示。
//! - 长树提醒（ADR-0036 D62 第 3 点）：`parse.confirm_minutes` 与交互钩子经 [`ParseRequest`] 交给消费循环，命令层不参与判断。
//! - 下一步建议（PLT-018）：解析有失败时建议 `clairmap parse status --failed`；只插值 ID，这里没有可插值的 ID。
//! - [`doc_show_parts`]：供 `doc show` 读取解析摘要、处理链与内容页。
//!
//! # 重新入队的事务
//!
//! `parse run --retry-failed`、`unsupported` 的自动重排（D51 第 6 点）与 `doc reparse` 的代次加一各在消费运行**之前**的一个写事务里
//! （规范第 12.8 节“先入队再消费”）。写事务必须经审计写入口（LOG-003），所以它们各记一条 `parse` 的单事务事件，`detail` 只有
//! `requeued`（重新入队的个数）；长操作自己的 begin / done（或 failed）两条事件不受影响（第 14.5 节）。
//!
//! # OCR 缓存的清空
//!
//! `parse clear-cache`（ADR-0038 D86 第 4 点）是一个单事务写，记一条 `ocr_cache_clear`，`detail` 只有 `removed`（删掉的项数）。
//! 不碰解析队列与解析结果，也不启动沙箱。
//!
//! # 红线
//!
//! 错误信息、建议与结果数据里没有资料的名称、路径与内容；下一步建议只插值文档 ID。

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::config::{OcrConfig, ParseConfig, SandboxConfig, SandboxLevel};
use clairmap_contracts::extract_cmd::ExtractSummary;
use clairmap_contracts::ingest::ReadAs;
use clairmap_contracts::parse_cmd::{
    DocReparseParams, ParseCacheCleared, ParseClearCacheParams, ParseEstimate, ParseRunParams,
    ParseStatus, ParseStatusParams, ParseSummary,
};
use clairmap_contracts::read_as::ParseRunReadAs;
use clairmap_contracts::registered::RegisteredHold;
use clairmap_contracts::system::{MinLevelSource, ProductLocation};
use clairmap_contracts::worker::{Missing, Reason};
use serde_json::{Value, json};

use super::ingest::{ingest_error, read_session, write_session};
use super::password::add_to_book;
use super::project::command_error as project_command_error;
use super::registered::{self, Batch, Consent, Gate, OcrReady};
use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, Reply, Scope,
    is_plain_id,
};
use crate::Engine;
use crate::infra::db::{AuditDetail, DbError, OpError, OpSpec, SqlError, Tx, WriteError};
use crate::infra::jobs;
use crate::infra::sandbox::{
    AbortCause, OcrRun, ProductPaths, RunAbort, RunContext, install_dirs, platform_max_level,
    volumes,
};
use crate::infra::vault::Vault;
use crate::modules::extract as extract_mod;
use crate::modules::ingest::{self, Reparse, StateProbe};
use crate::modules::parse::{self, ParseError, ParseOutcome, ParseRequest, SessionInputs, Trigger};
use crate::modules::project::{self, ProjectError, ProjectSession};
use crate::runtime::Runtime;

/// 命令组。
pub(super) const GROUPS: &[Group] = &[Group {
    name: "parse",
    summary: "解析：手动消费解析队列、查看解析状态、清空 OCR 缓存（导入与随手记默认会自动解析，不必手动运行）",
}];

const DEFAULT_LIMIT_HELP: &str = "缺省 100，上限 10000";

const RUN_ARGS: &[ArgSpec] = &[
    super::pipeline::UNTIL_ARG,
    PROJECT_ARG,
    ArgSpec::option(
        "limit",
        "个数",
        "至多处理这么多个任务；缺省直到队列空。本次运行里的重试不另算",
    )
    .integer(),
    ArgSpec::flag("retry_failed", "先把失败的任务重新入队（代次加一），再消费"),
    ArgSpec::flag(
        "resume_held",
        "先把暂缓的任务放回队列再消费（长树的预计耗时超过阈值时选了“暂缓”的任务）；缺省放回本项目的全部",
    ),
    ArgSpec::positional(
        "document",
        "文档",
        "只放回这一棵树：该压缩包或树里任一成员的文档 ID 或前缀（规则同 doc show）；必须与 --resume-held 同用",
    ),
    ArgSpec::flag(
        "no_ocr",
        "本次不识别图片里的文字（尺寸、元数据、二维码照常；之后用 --ocr-pending 补做）",
    ),
    ArgSpec::flag(
        "ocr_pending",
        "先把跳过了文字识别的图片（OCR 关闭或模型不可用时解析的）重新入队，再消费；上面有人工处理过的实体的资料先留着并列出来",
    ),
    ArgSpec::flag(
        "invalidate_registered",
        "与 --ocr-pending 同用：上面有人工处理过的实体的那几份也做；要先看过名单，再带上名单给出的 --registered-confirmation",
    ),
    REGISTERED_CONFIRMATION,
];

const REGISTERED_CONFIRMATION: ArgSpec = ArgSpec::option(
    "registered_confirmation",
    "代号",
    "确认时看到的名单代号；名单变过就不做，重新列出来",
);

const LIST_REGISTERED: ArgSpec = ArgSpec::flag(
    "list_registered",
    "只列出重新解析会影响哪些人工处理过的实体，什么都不做",
);

const STATUS_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag("failed", "列出失败的文档与原因"),
    ArgSpec::option("limit", "条数", DEFAULT_LIMIT_HELP).integer(),
    ArgSpec::option("offset", "条数", "跳过前面的若干条（分页）").integer(),
];

const CLEAR_CACHE_ARGS: &[ArgSpec] = &[PROJECT_ARG];

const REPARSE_ARGS: &[ArgSpec] = &[
    super::pipeline::UNTIL_ARG,
    ArgSpec::positional("document", "文档", "文档 ID 或前缀，规则同 doc show").required(),
    ArgSpec::flag(
        "invalidate_registered",
        "这份资料上有人工处理过的实体时也照做：重新解析后可能要重新登记，做完会写明谁没了、怎么找回",
    ),
    REGISTERED_CONFIRMATION,
    LIST_REGISTERED,
    PROJECT_ARG,
    super::ingest::READ_AS_ARG,
];

/// 解析命令的定义，顺序即完整帮助中的顺序。`parse run` 不进简要帮助（自动解析是常态，D55 第 8 点）。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "parse.run",
            "手动消费本项目的解析队列（导入与随手记之后会自动解析；沙箱不可用时任务留在队列里）",
            |engine, params: ParseRunParams| parse_run(engine, params),
        )
        .args(RUN_ARGS)
        .examples(&[
            Example {
                note: "处理队列里全部待解析的文档",
                command: "clairmap parse run",
            },
            Example {
                note: "只处理 50 个任务",
                command: "clairmap parse run --limit 50",
            },
            Example {
                note: "把失败的任务重新入队后再解析，以 JSON 输出结果",
                command: "clairmap parse run --retry-failed --json",
            },
            Example {
                note: "把暂缓的任务放回队列（全部，或只放回某个压缩包那棵树）再解析",
                command: "clairmap parse run --resume-held",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[
            AuditAction::Parse,
            AuditAction::Extract,
            AuditAction::GraphProject,
            AuditAction::SearchIndex,
            AuditAction::PasswordAdd,
        ])
        .needs_state()
        .sample(sample_run)
        .next_steps(parse_next_steps),
        CommandSpec::engine(
            "parse.status",
            "查看解析队列的状态：各状态的任务数、失败原因的分类计数",
            |engine, params: ParseStatusParams| parse_status(engine, params).map(Reply::ok),
        )
        .args(STATUS_ARGS)
        .examples(&[
            Example {
                note: "查看队列",
                command: "clairmap parse status",
            },
            Example {
                note: "列出失败的文档与原因",
                command: "clairmap parse status --failed",
            },
            Example {
                note: "以 JSON 输出",
                command: "clairmap parse status --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .next_steps(status_next_steps),
        CommandSpec::engine(
            "parse.clear-cache",
            "清空本项目的 OCR 缓存（只影响之后重新解析的速度，不改已有的解析结果）",
            |engine, params: ParseClearCacheParams| parse_clear_cache(engine, params),
        )
        .args(CLEAR_CACHE_ARGS)
        .examples(&[
            Example {
                note: "清空当前项目的 OCR 缓存",
                command: "clairmap parse clear-cache",
            },
            Example {
                note: "清空指定项目的 OCR 缓存，以 JSON 输出删掉的项数",
                command: "clairmap parse clear-cache --project 临澜科技 --json",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::OcrCacheClear])
        .needs_state()
        .sample(sample_clear_cache),
        CommandSpec::engine(
            "doc.reparse",
            "重新解析一个文档：代次加一入队后接着消费；新一代成功后旧结果的块不再保留",
            |engine, params: DocReparseParams| doc_reparse(engine, params),
        )
        .args(REPARSE_ARGS)
        .examples(&[
            Example {
                note: "重新解析一个文档",
                command: "clairmap doc reparse doc_0192f3c17a2e7b108c3d5e4f60718293",
            },
            Example {
                note: "只给 ID 前缀，以 JSON 输出",
                command: "clairmap doc reparse doc_0192f3c1 --json",
            },
            Example {
                note: "这份 .txt 是制表符分隔的表，按表格重新解析",
                command: "clairmap doc reparse doc_0192f3c1 --read-as table",
            },
            Example {
                note: "撤回指定，改回原来的读法",
                command: "clairmap doc reparse doc_0192f3c1 --read-as auto",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[
            AuditAction::Parse,
            AuditAction::Extract,
            AuditAction::GraphProject,
            AuditAction::SearchIndex,
            AuditAction::PasswordAdd,
        ])
        .needs_state()
        .sample(sample_doc)
        .next_steps(parse_next_steps),
        super::reparse_changed::spec(),
    ]
}

// ---------------------------------------------------------------------------------------------
// 一致性测试用的示例参数
// ---------------------------------------------------------------------------------------------

fn sample_tree(scratch: &Path) -> String {
    let dir = scratch.join("parse-sample");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("甲.txt"), "示例内容甲");
    dir.display().to_string()
}

/// 先导入一个文件（任务随入库入队），返回空参数：`parse run` 处理它的队列。
fn sample_run(engine: &Engine, scratch: &Path) -> Value {
    let _ = engine.run_command(
        "import",
        json!({ "paths": [sample_tree(scratch)], "no_parse": true }),
    );
    json!({})
}

/// `parse clear-cache` 不需要参数：缓存是空的也照常记一条审计事件（`removed = 0`）。
fn sample_clear_cache(_engine: &Engine, _scratch: &Path) -> Value {
    json!({})
}

fn sample_doc(engine: &Engine, scratch: &Path) -> Value {
    let report = engine
        .run_command(
            "import",
            json!({ "paths": [sample_tree(scratch)], "no_parse": true }),
        )
        .map_or(Value::Null, |reply| reply.data);
    // `doc reparse` 只在最新一代任务已经结束时新建一代（规范第 12.8 节）：先把队列消费掉（没有 worker 的环境里它什么也不做）。
    let _ = engine.run_command("parse.run", json!({}));
    let document = report
        .get("items")
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .find_map(|item| item.get("document_id").and_then(Value::as_str))
        })
        .unwrap_or("doc_00000000");
    json!({ "document": document })
}

// ---------------------------------------------------------------------------------------------
// 一次消费运行（四种触发方式共用）
// ---------------------------------------------------------------------------------------------

/// 生效的沙箱配置（`sandbox.*`，本机层面：缺省 → 全局文件 → 环境变量；`min_level` 只认全局文件）。与 `doctor` 同一规则；
/// 配置读不出时按缺省值并记来源为 `default`（消费运行的 `prepare` 会按它判等级）。
///
/// 发现不生效的环境变量 `CLAIRMAP_SANDBOX_MIN_LEVEL` 时写一条一次性提示（规范第 14.2 节第 1 步、第 5.5 节；文字与 `config` 命令
/// 的是同一句，只有变量名与生效的等级，不回显变量的值）。
pub(super) fn sandbox_config(
    engine: &Engine,
    runtime: &Runtime,
) -> (SandboxConfig, MinLevelSource) {
    match crate::config::resolve(&runtime.locations.data_dir.path, engine.env(), None) {
        Ok(resolved) => {
            let from_file = crate::config::find_key(crate::config::MIN_LEVEL_KEY)
                .is_ok_and(|info| resolved.file.is_set(info));
            if let Some(notice) = resolved.min_level_env_notice() {
                engine.push_notices(vec![notice]);
            }
            (
                resolved.config.sandbox,
                if from_file {
                    MinLevelSource::File
                } else {
                    MinLevelSource::Default
                },
            )
        }
        Err(_) => (SandboxConfig::default(), MinLevelSource::Default),
    }
}

/// 生效的 OCR 配置（`ocr.*`，本机层面：缺省 → 全局文件 → 环境变量；不进项目层）。读不出时按缺省值（启用、线程数自动），
/// 与沙箱配置同一规则。
pub(super) fn ocr_config(engine: &Engine, runtime: &Runtime) -> OcrConfig {
    crate::config::resolve(&runtime.locations.data_dir.path, engine.env(), None)
        .map(|resolved| resolved.config.ocr)
        .unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    static TEST_OCR: std::cell::Cell<Option<OcrReady>> = const { std::cell::Cell::new(None) };
}

/// 测试：本线程里当作识别能用（`true`）或没有模型（`false`）；测试环境里没有真的模型。
#[cfg(test)]
pub(crate) fn set_test_ocr(ready: bool) {
    TEST_OCR.set(Some(if ready {
        OcrReady::Ready
    } else {
        OcrReady::NoModel
    }));
}

/// 文字识别现在能不能做。`verify` 时逐份核对模型的哈希，与 worker 预加载时同一张表；否则只看文件在不在（状态每隔几秒查一次）。
pub(super) fn ocr_ready(
    enabled: bool,
    locations: &crate::paths::Locations,
    verify: bool,
) -> OcrReady {
    use crate::doctor::ocr::model_state;
    use clairmap_contracts::ocr::{MODEL_DIR, MODELS};
    use clairmap_contracts::system::OcrModelState;
    #[cfg(test)]
    if let Some(ready) = TEST_OCR.get() {
        return ready;
    }
    if !enabled {
        return OcrReady::Disabled;
    }
    let ready = install_dirs().is_ok_and(|dirs| {
        let dir = dirs
            .paths(&locations.data_dir.path, &locations.key_dir.path)
            .runtime_dir
            .join(MODEL_DIR);
        MODELS.iter().all(|model| {
            if verify {
                model_state(&dir, model) == OcrModelState::Ok
            } else {
                dir.join(model.file).is_file()
            }
        })
    });
    if ready {
        OcrReady::Ready
    } else {
        OcrReady::NoModel
    }
}

/// 消费运行的上下文：产品位置（程序目录、运行时目录、数据目录、密钥目录）、项目目录、沙箱配置。取不到当前可执行文件的
/// 位置时 `INTERNAL`（提示运行 doctor）。
pub(super) fn run_context<'a>(
    dirs: &'a crate::infra::sandbox::InstallDirs,
    runtime: &'a Runtime,
    session: &'a ProjectSession,
    config: &'a SandboxConfig,
    ocr: OcrRun,
) -> RunContext<'a> {
    let paths: ProductPaths<'a> = dirs.paths(
        &runtime.locations.data_dir.path,
        &runtime.locations.key_dir.path,
    );
    RunContext {
        paths,
        project_dir: &session.dir,
        config,
        ocr,
    }
}

/// YARA 分类与规则编译检查要用的沙箱环境（`modules::extract::classify::SandboxEnv`）：产品位置与生效的沙箱配置。
/// 取不到当前可执行文件的位置时为空：分类留到下一次运行（任务留在队列），编译检查按“引擎不可用”告警，
/// 程序目录的问题由 doctor 报（能提醒就不拒绝）。
pub(super) fn sandbox_env(engine: &Engine, runtime: &Runtime) -> Option<extract_mod::SandboxEnv> {
    let (config, _) = sandbox_config(engine, runtime);
    sandbox_env_with(runtime, config)
}

/// 同 [`sandbox_env`]，沙箱配置由调用方给（消费运行已经解析过配置：自动抽取复用它，环境变量
/// `CLAIRMAP_SANDBOX_MIN_LEVEL` 不生效的一次性提示只推一次）。
pub(super) fn sandbox_env_with(
    runtime: &Runtime,
    config: SandboxConfig,
) -> Option<extract_mod::SandboxEnv> {
    let dirs = install_dirs().ok()?;
    let paths: ProductPaths<'_> = dirs.paths(
        &runtime.locations.data_dir.path,
        &runtime.locations.key_dir.path,
    );
    Some(extract_mod::SandboxEnv::new(&paths, config))
}

/// 当前可执行文件的位置（程序目录与运行时目录）。取不到时 `INTERNAL`（提示运行 doctor）。
pub(super) fn install_dirs_or_fail() -> Result<crate::infra::sandbox::InstallDirs, CommandError> {
    install_dirs().map_err(|error| {
        CommandError::new(
            ErrorCode::Internal,
            format!("取不到程序目录，无法启动沙箱：{error}"),
        )
        .with_hint("运行 clairmap doctor 查看程序目录与运行时目录的状态")
    })
}

/// `parse.*` 配置的生效值（缺省 → 全局文件 → 该项目的项目层 → 环境变量，`config::resolve`）：长树的提醒阈值与非交互时的策略。
/// 读不出时按缺省值（30 分钟、继续），与沙箱配置同一规则。
fn parse_config(engine: &Engine, runtime: &Runtime, session: &ProjectSession) -> ParseConfig {
    let stored = project::config_values(&runtime.global, &session.id).unwrap_or_default();
    crate::config::resolve(
        &runtime.locations.data_dir.path,
        engine.env(),
        Some(&stored),
    )
    .map(|resolved| resolved.config.parse)
    .unwrap_or_default()
}

#[cfg(test)]
struct QueueOutcome {
    parse: ParseOutcome,
    extract: Option<ExtractSummary>,
}

pub(super) fn parse_batch(
    engine: &Engine,
    session: &ProjectSession,
    trigger: Trigger,
    limit: Option<u64>,
    no_ocr: bool,
    sandbox: (&SandboxConfig, MinLevelSource),
    batch_time: Option<parse::ParseSlice<'_>>,
) -> Result<ParseOutcome, ParseError> {
    let runtime = engine.runtime().map_err(|error| {
        // 运行时加载失败（初始化、主密钥）：按原命令的错误码报，这里只能把它包成数据库层的“参数不合法”
        let _ = error;
        ParseError::Db(DbError::InvalidOptions("运行时不可用"))
    })?;
    let (config, min_level_source) = sandbox;
    let dirs = install_dirs_or_fail()
        .map_err(|_| ParseError::Db(DbError::InvalidOptions("产品位置不可用")))?;
    let ocr = ocr_config(engine, &runtime);
    let ocr = OcrRun {
        enabled: ocr.enabled && !no_ocr,
        threads: ocr.threads,
    };
    let run = run_context(&dirs, &runtime, session, config, ocr);
    let project_id = session.id.clone();
    let probe_runtime = Arc::clone(&runtime);
    let parse = parse_config(engine, &runtime, session);
    let request = ParseRequest {
        trigger,
        limit,
        batch_time,
        run,
        min_level_source,
        state_probe: Some(StateProbe::new(move || {
            project::registry_state(&probe_runtime.project_env(), &project_id)
        })),
        progress: None,
        prompts: engine.parse_prompts(parse.on_long_tree),
        confirm_minutes: parse.confirm_minutes,
        #[cfg(test)]
        fault: None,
    };
    let vault = Vault::open(&session.dir, &session.keys)
        .map_err(|_| ParseError::Db(DbError::InvalidOptions("对象存储不可用")))?;
    let ids = crate::infra::ids::HmacIds::new(session.keys.id_key());
    let mut inputs = SessionInputs::new(&session.db);
    if session.db.read(crate::infra::jobs::changed_parse_queued)? {
        let model = runtime
            .global
            .read(crate::modules::llm::run::reparse_models)?;
        let ocr = ocr_ready(ocr.enabled, &runtime.locations, false) == OcrReady::Ready;
        inputs = inputs.with_changed_sources(ocr, model.note, model.block);
    }
    std::thread::scope(|scope| {
        let mut broker = crate::infra::sandbox::pool::Broker::new(scope);
        parse::run_parse(session, &request, &vault, &ids, &inputs, &mut broker)
    })
}

/// 自动抽取要不要跑：排着的抽取任务数，有沙箱环境时再加排着的分类任务数（没有沙箱环境时分类做不了，任务留在队列，
/// 不因它们登记长操作）。没有启用的 YARA 规则时排着的分类任务照样算：跑一次就由 `classify::drain` 收掉，之后不再触发。
pub(super) fn auto_extract_due(
    view: &crate::infra::db::Query<'_>,
    sandbox: bool,
) -> Result<u64, SqlError> {
    let kinds: &[jobs::JobKind] = if sandbox {
        &[jobs::JobKind::Extract, jobs::JobKind::Classify]
    } else {
        &[jobs::JobKind::Extract]
    };
    jobs::queued_count_of(view, kinds)
}

/// 等级的文本（`L0`–`L3`），与 `doctor`、审计 detail 的写法一致。
fn level_text(level: SandboxLevel) -> &'static str {
    match level {
        SandboxLevel::L0 => "L0",
        SandboxLevel::L1 => "L1",
        SandboxLevel::L2 => "L2",
        SandboxLevel::L3 => "L3",
    }
}

/// 缺失项的代号（契约里的小写文本，如 `n`、`f_lock_only`）。
fn missing_code(item: Missing) -> String {
    serde_json::to_value(item)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// 消费运行的结果数据 → 契约（规范第 14.6 节）。`trigger` 由调用方给（结果数据里要它，而 `ParseOutcome` 没有）。
pub(super) fn summary_of(trigger: Trigger, outcome: &ParseOutcome) -> ParseSummary {
    let counts = &outcome.counts;
    let failures: std::collections::BTreeMap<String, u64> = counts
        .reasons
        .iter()
        .map(|(reason, count)| {
            (
                serde_json::to_value(reason)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_string))
                    .unwrap_or_default(),
                *count,
            )
        })
        .collect();
    ParseSummary {
        op_id: outcome.op_id.clone(),
        trigger: trigger.as_str().to_string(),
        taken: counts.taken,
        done: counts.done,
        failed: counts.failed,
        unsupported: counts.unsupported,
        blocked: counts.blocked,
        retried: counts.retried,
        redirected: counts.redirected,
        truncated: counts.truncated,
        failures,
        warnings: clairmap_contracts::parse_cmd::ParseWarnings {
            truncated: counts.warnings.get("truncated").copied().unwrap_or(0),
            nul_removed: counts.warnings.get("nul_removed").copied().unwrap_or(0),
            external_refs: counts.warnings.get("external_refs").copied().unwrap_or(0),
            hidden_content: counts.warnings.get("hidden_content").copied().unwrap_or(0),
        },
        held: outcome.held,
        children_published: outcome.children_published,
        estimate: outcome.estimate.map(|estimate| ParseEstimate {
            remaining_secs: estimate.remaining_secs,
            confirm_minutes: estimate.confirm_minutes,
            basis: estimate.basis.to_string(),
            long_trees: estimate.long_trees,
        }),
        sandbox_level: level_text(outcome.sandbox_level).to_string(),
        degraded: outcome.degraded,
        missing: outcome.missing.clone(),
        net_basis: outcome.net_basis,
        exposed_volumes: outcome.exposed_volumes.clone(),
        limit_reached: outcome.limit_reached,
        parse_unavailable: false,
        unprotected_locations: Vec::new(),
        conflict: false,
        // 抽取阶段的结果由命令层在自动接续之后填（ADR-0039 D93 第 4 点；s8-a4）。
        extract: None,
        pipeline: None,
        registered_loss: None,
        read_as: None,
    }
}

// ---------------------------------------------------------------------------------------------
// 一次性提示（规范第 5.4、5.5、14.6 节；sandbox.md 第 3.8 节）
// ---------------------------------------------------------------------------------------------

/// 降级提示（实际等级低于本平台在 M1 能达到的最高等级）：一次消费运行一条，列出缺失项的代号（第 5.4 节“提示”那一条）。
fn degraded_notice(level: SandboxLevel, missing: &[Missing]) -> String {
    let codes: Vec<String> = missing.iter().map(|item| missing_code(*item)).collect();
    let mut text = format!(
        "提示：本次解析的沙箱等级为 {}，低于本平台能达到的最高等级 {}，解析照常进行（每次解析提示一次）",
        level_text(level),
        level_text(platform_max_level(
            clairmap_platform::sandbox::Platform::current()
        ))
    );
    if level < SandboxLevel::L2 {
        text.push_str("；低于 L2，解析进程的隔离不完整");
    }
    let codes = if codes.is_empty() {
        "无".to_string()
    } else {
        codes.join("、")
    };
    text.push_str("。缺失项：");
    text.push_str(&codes);
    text.push_str("。运行 clairmap doctor 查看详情与修复建议。");
    text
}

/// 要检查的卷超过上限（Windows）：超出的部分没有检查。
const VOLUME_LIST_TRUNCATED_NOTICE: &str = "要检查的卷超过 256 个，超出的部分没有检查：它们若没有访问控制，沙箱同样挡不住解析进程读写其中的文件。解析照常进行。";

/// 一次消费运行（全部或部分完成）之后的一次性提示：降级一条（列出缺失项）、沙箱挡不住的每个卷一条、有卷未能检查一条、
/// 要检查的卷超过上限一条。只有计数、枚举、缺失项代号与产品自己的卷路径，不含资料的名称、路径与内容（LOG-004）。
pub(super) fn push_run_notices(engine: &Engine, outcome: &ParseOutcome) {
    let mut notices = Vec::new();
    if outcome.degraded {
        notices.push(degraded_notice(outcome.sandbox_level, &outcome.missing));
    }
    for (root, file_system) in outcome
        .exposed_volumes
        .iter()
        .zip(outcome.exposed_file_systems.iter())
    {
        notices.push(volumes::exposed_volume_reminder(
            Path::new(root),
            file_system.as_deref(),
        ));
    }
    if outcome.unchecked_roots > 0 {
        notices.push(volumes::unchecked_volumes_reminder(outcome.unchecked_roots));
    }
    if outcome.volume_list_truncated {
        notices.push(VOLUME_LIST_TRUNCATED_NOTICE.to_string());
    }
    engine.push_notices(notices);
}

/// 自动消费没有完成时的一条提示（第 14.3 节：原命令照常成功，只提示）。沙箱拒绝（含产品位置在挡不住的卷上，带挪法）、
/// 已有存活的消费运行、中途停止、数据库忙、项目状态变化各是固定文字；只有 `Archived` 不在这里提示（命令层记账时另有说法）。
pub(super) fn auto_failure_notice(error: &ParseError) -> Option<String> {
    Some(match error {
        ParseError::Unavailable { abort } => match abort.reason {
            Reason::LocationUnprotected => format!(
                "没有接着解析，文档留在解析队列里（不影响刚才保存的内容）。{}修好位置后运行 clairmap parse run，或等下一次导入、随手记时自动解析。",
                volumes::location_unprotected_refusal(&abort.unprotected)
            ),
            _ => format!(
                "没有接着解析：{}（{}）。文档留在解析队列里，不影响刚才保存的内容；运行 clairmap doctor 查看原因与修复建议，修好后运行 clairmap parse run。",
                abort_message(abort),
                crate::infra::jobs::reason_class(abort.reason)
            ),
        },
        ParseError::Conflict => "本项目已有一个解析运行在进行：这次没有接着解析，文档留在解析队列里，由那个运行或之后的解析处理（clairmap parse status 查看队列）。".to_string(),
        ParseError::Stopped { reason, .. } => format!(
            "解析中途停止（{}），已完成的结果保留；其余任务留在队列里，不影响刚才保存的内容。运行 clairmap doctor 查看原因与修复建议，修好后运行 clairmap parse run。",
            crate::infra::jobs::reason_class(*reason)
        ),
        ParseError::Archived => return None,
        ParseError::Busy
        | ParseError::StateChanged { .. }
        | ParseError::Db(_) => format!(
            "{}。文档留在解析队列里，不影响刚才保存的内容。",
            error
        ),
        #[cfg(test)]
        ParseError::Crashed => "模拟的进程中断".to_string(),
    })
}

/// 登记之后复核发现项目已归档（`ParseError::Archived`）：全局链记一条 `denied`（规则同导入，PRJ-006），返回应抛出的错误。
fn archived_denied(runtime: &Runtime, session: &ProjectSession) -> CommandError {
    match project::record_denied(
        &runtime.project_env(),
        AuditAction::Parse,
        &session.id,
        project::PROJECT_ARCHIVED_CLASS,
    ) {
        ProjectError::Archived { .. } => CommandError::new(
            ErrorCode::Denied,
            "项目已归档，不能解析（解析开始前被并发归档）",
        )
        .with_hint("先运行 clairmap project unarchive 恢复项目，再运行 clairmap parse run"),
        // 记账本身失败（审计写入失败）：操作按失败处理。
        other => project_command_error(other),
    }
}

/// `parse run` / `doc reparse` 的错误映射（第 14.3 节）：另一个消费运行存活 `CONFLICT`；沙箱拒绝 `SANDBOX_UNAVAILABLE`
/// （产品位置在挡不住的卷上时，说明是哪处位置、怎么挪）；项目库被占用 `CONFLICT`；项目已归档 `DENIED`；其余 `INTERNAL`。
pub(super) fn parse_failure(error: ParseError) -> CommandError {
    match error {
        ParseError::Unavailable { ref abort } => {
            if abort.reason == Reason::LocationUnprotected && !abort.unprotected.is_empty() {
                return CommandError::new(
                    ErrorCode::SandboxUnavailable,
                    format!(
                        "文件解析不可用：产品自己的位置在沙箱挡不住的卷上。\n{}",
                        volumes::location_unprotected_refusal(&abort.unprotected)
                    ),
                )
                .with_hint("任务留在队列里；挪好位置后重跑。运行 clairmap doctor 查看全部位置");
            }
            CommandError::new(
                ErrorCode::SandboxUnavailable,
                format!(
                    "文件解析没有开始：{}（{}）",
                    abort_message(abort),
                    crate::infra::jobs::reason_class(abort.reason)
                ),
            )
            .with_hint("运行 clairmap doctor 查看沙箱的原因与修复建议；任务留在队列里，修好后重跑")
        }
        ParseError::Stopped { reason, .. } => CommandError::new(
            ErrorCode::SandboxUnavailable,
            format!(
                "解析中途停止（{}），已完成的结果保留，其余任务留在队列里；运行 doctor 查看原因",
                crate::infra::jobs::reason_class(reason)
            ),
        ),
        ParseError::Conflict => {
            CommandError::new(ErrorCode::Conflict, "本项目已有一个解析运行正在进行")
                .with_hint("等它结束后重跑；导入与随手记之后会自动解析，不必手动运行")
        }
        ParseError::Archived => CommandError::new(ErrorCode::Denied, "项目已归档，不能解析"),
        ParseError::StateChanged { .. } => CommandError::new(
            ErrorCode::Conflict,
            "项目的状态在解析开始时发生了变化，解析没有开始",
        ),
        ParseError::Busy => CommandError::new(
            ErrorCode::Conflict,
            "项目库长时间被占用，解析已中止；已完成的结果保留，请稍后重试",
        ),
        ParseError::Db(DbError::Busy { .. }) | ParseError::Db(DbError::OpConflict) => {
            CommandError::new(
                ErrorCode::Conflict,
                "项目库被另一个进程长时间占用，解析没有完成",
            )
            .with_hint("稍后重试；已完成的结果保留")
        }
        ParseError::Db(DbError::Audit(_)) => {
            CommandError::new(ErrorCode::Internal, "审计写入失败，解析没有完成")
        }
        ParseError::Db(DbError::Integrity { .. } | DbError::WrongDatabase { path: _ }) => {
            CommandError::new(ErrorCode::Integrity, "项目库完整性检查失败")
        }
        ParseError::Db(DbError::Sql(error)) if error.is_integrity() => {
            CommandError::new(ErrorCode::Integrity, "项目库完整性检查失败")
        }
        ParseError::Db(error) => match error.environment() {
            Some(reason) => crate::runtime::unreadable("项目库", reason),
            None => CommandError::new(ErrorCode::Internal, "解析失败：项目库读写错误")
                .with_hint("运行 clairmap doctor 查看数据目录与项目库的状态"),
        },
        #[cfg(test)]
        ParseError::Crashed => CommandError::new(ErrorCode::Internal, "模拟的进程中断"),
    }
}

/// 自动消费没有进行的原因与结果数据要的标志（[流水线接续](super::pipeline) 用它变成带标志的结果数据；`parse run` / `doc reparse` 以
/// 带结果数据的失败收场，第 14.3 节）。
pub(super) struct ParseNotStarted {
    pub reason: NotStarted,
    /// `location_unprotected` 时命中的位置。
    pub unprotected: Vec<ProductLocation>,
}

/// 没有进行的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NotStarted {
    /// `prepare` 中止：沙箱拒绝（`sandbox_unavailable`、`location_unprotected`、`worker_unavailable`）。具体原因、情形与命中的
    /// 位置在原错误 `ParseError::Unavailable { abort }` 里：错误映射（[`parse_failure`]）与提示文字（[`auto_failure_notice`]）
    /// 都用原错误，这里不复制。
    Unavailable,
    /// 本项目已有存活的消费运行。
    Conflict,
}

/// 把自动消费的失败转成结果数据（原命令照常成功；`parse run` / `doc reparse` 则以它为带结果的失败）。
pub(super) fn not_started_summary(trigger: Trigger, not_started: &ParseNotStarted) -> ParseSummary {
    let mut summary = summary_of(
        trigger,
        &ParseOutcome {
            op_id: String::new(),
            counts: Default::default(),
            sandbox_level: SandboxLevel::L0,
            degraded: false,
            missing: Vec::new(),
            net_basis: None,
            exposed_volumes: Vec::new(),
            exposed_file_systems: Vec::new(),
            unchecked_roots: 0,
            volume_list_truncated: false,
            limit_reached: false,
            held: 0,
            children_published: 0,
            estimate: None,
        },
    );
    match not_started.reason {
        NotStarted::Unavailable => {
            summary.parse_unavailable = true;
            summary.unprotected_locations = not_started.unprotected.clone();
        }
        NotStarted::Conflict => summary.conflict = true,
    }
    summary
}

/// `doc show` 的解析摘要、处理链与内容页。`imported_at` 是首次出处的导入时间（`doc show` 已有）。
///
/// 数据来自 [`parse::detail_parts`]（最新一代的结果行、全部代次的尝试记录、可选的一页块）。只读；`engine` 现在用不到，
/// 留着是为了将来需要沙箱配置或运行时的情形。
pub(super) fn doc_show_parts(
    engine: &Engine,
    session: &ProjectSession,
    document_id: &str,
    imported_at: Option<&str>,
    content: Option<(u32, u32)>,
) -> Result<parse::DetailParts, CommandError> {
    let _ = engine;
    session
        .db
        .read(|view| parse::detail_parts(view, document_id, imported_at, content))
        .map_err(|error| parse_failure(ParseError::Db(error)))
}

// ---------------------------------------------------------------------------------------------
// 命令实现
// ---------------------------------------------------------------------------------------------

fn abort_message(abort: &RunAbort) -> String {
    match abort.cause {
        AbortCause::BelowMinimum => "预计的沙箱等级低于配置的最低等级".to_string(),
        AbortCause::WhitelistOverlap => {
            "沙箱的读白名单与数据目录、密钥目录或项目目录互相包含".to_string()
        }
        AbortCause::RuntimeAcl => "运行时目录的授权读回不过".to_string(),
        AbortCause::WerExclusionUnavailable => "WER 排除登记缺失且自动补登记失败".to_string(),
        AbortCause::ReadbackMismatch => "worker 的外部读回与施加的措施不一致".to_string(),
        AbortCause::NetCheckFailed => "worker 的网络自检没有通过".to_string(),
        AbortCause::VolumeCheckFailed => "卷自检没有得到合格的答复".to_string(),
        AbortCause::LocationUnprotected => "产品自己的位置在沙箱挡不住的卷上".to_string(),
        AbortCause::WorkerMissing => "找不到 worker 可执行文件或 runtime 子目录".to_string(),
        AbortCause::WorkerFailed => "worker 没有正常启动".to_string(),
        AbortCause::Unsupported => "本平台或本构建不支持沙箱启动".to_string(),
    }
}

/// 消费运行的失败怎样收场：没有进行（带标志的结果数据；沙箱拒绝或已有存活的运行），或其他错误（按错误码报）。
pub(super) enum Failure {
    NotStarted(ParseNotStarted),
    Other(ParseError),
}

/// 把 [`ParseError::Unavailable`] / `Conflict` 归为“没有进行”，其余原样保留。
pub(super) fn classify_failure(error: ParseError) -> Failure {
    match not_started_of(&error) {
        Some(not_started) => Failure::NotStarted(not_started),
        None => Failure::Other(error),
    }
}

/// “没有进行”对应的原因与标志（沙箱拒绝：原因、情形与命中的位置；已有存活的运行）；其他失败为 `None`。
fn not_started_of(error: &ParseError) -> Option<ParseNotStarted> {
    match error {
        ParseError::Unavailable { abort } => Some(ParseNotStarted {
            reason: NotStarted::Unavailable,
            unprotected: abort.unprotected.iter().map(|item| item.location).collect(),
        }),
        ParseError::Conflict => Some(ParseNotStarted {
            reason: NotStarted::Conflict,
            unprotected: Vec::new(),
        }),
        _ => None,
    }
}

/// `parse run` / `doc reparse` 遇到沙箱拒绝或已有存活的运行（规范第 14.3 节：报 `SANDBOX_UNAVAILABLE` / `CONFLICT`）：
/// 带结果数据的失败——`data` 是标志为真的结果数据（`parse_unavailable` 或 `conflict`），`error` 是对应的错误码与说明
/// （由原错误经 [`parse_failure`] 映射，保留“哪处位置、怎么挪”），与 `import` 的 `PARTIAL` 同一形态（command-api.md 第 2 节），
/// `--json` 与 MCP 的使用者都看得到原因。
fn not_started_reply(trigger: Trigger, error: ParseError) -> Reply<ParseSummary> {
    let Some(not_started) = not_started_of(&error) else {
        unreachable!("只有沙箱拒绝与冲突按“没有进行”收场：{error:?}");
    };
    Reply::failed(
        not_started_summary(trigger, &not_started),
        parse_failure(error).info(),
    )
}

/// 消费运行的结果 → 命令结果：成功为数据（先给一次性提示）；“没有进行”为带结果数据的失败（`SANDBOX_UNAVAILABLE` /
/// `CONFLICT`）；其余为错误。
/// 消费运行失败时的应答：中途停止的运行已经跑了一部分，降级、挡不住的卷这些提示照常给（计数在错误之外没有别的渠道）；
/// 没有开始的（沙箱拒绝、冲突）是带结果数据的失败，其余按 [`parse_failure`]。
fn failure_reply(
    engine: &Engine,
    trigger: Trigger,
    error: ParseError,
) -> Result<Reply<ParseSummary>, CommandError> {
    if let ParseError::Stopped { partial, .. } = &error {
        push_run_notices(engine, partial);
    }
    match not_started_of(&error) {
        Some(_) => Ok(not_started_reply(trigger, error)),
        None => Err(parse_failure(error)),
    }
}

/// 一次消费运行成功之后的结果数据：结束前的口令提示（[`offer_password`]，D63 第 5 点）可能再跑几次消费运行，
/// 计数累加成一份。
/// 把接着的一次消费运行（结束前的口令提示之后的那次）累加进结果数据：尝试数、失败原因、告警、暂缓数、发布的子文件数相加；
/// `blocked` 取后一次的（还在等口令的任务数，决定下一步建议）；`estimate` 与 `limit_reached` 取后一次的（整个队列的最新状况）；
/// 沙箱信息保持第一次运行的（同一次命令里各次运行的环境相同）；`op_id` 是第一次运行的。抽取阶段的结果按计数相加。
#[cfg(test)]
fn absorb_run(total: &mut ParseSummary, later: &QueueOutcome) {
    let next = summary_of(Trigger::Password, &later.parse);
    accumulate_summary(total, next);
    total.extract = merge_extract(total.extract.take(), later.extract.clone());
}

pub(super) fn accumulate_pipeline_summary(total: &mut Option<ParseSummary>, next: ParseSummary) {
    if let Some(first) = total {
        accumulate_summary(first, next);
    } else {
        *total = Some(next);
    }
}

fn accumulate_summary(total: &mut ParseSummary, next: ParseSummary) {
    total.taken += next.taken;
    total.done += next.done;
    total.failed += next.failed;
    total.unsupported += next.unsupported;
    total.blocked = next.blocked;
    total.retried += next.retried;
    total.redirected += next.redirected;
    total.truncated += next.truncated;
    for (reason, count) in next.failures {
        *total.failures.entry(reason).or_default() += count;
    }
    total.warnings.truncated += next.warnings.truncated;
    total.warnings.nul_removed += next.warnings.nul_removed;
    total.warnings.external_refs += next.warnings.external_refs;
    total.warnings.hidden_content += next.warnings.hidden_content;
    total.held += next.held;
    total.children_published += next.children_published;
    total.estimate = next.estimate;
    total.limit_reached = next.limit_reached;
}

/// 两次运行的抽取结果相加（同一次命令里口令提示之后的再次消费）：计数相加，标识与规则集指纹保留第一次的，
/// `remaining`、`classify` 与 `unavailable` 取后一次的（整个队列的最新状况）。
pub(super) fn merge_extract(
    first: Option<ExtractSummary>,
    next: Option<ExtractSummary>,
) -> Option<ExtractSummary> {
    match (first, next) {
        (Some(mut first), Some(next)) => {
            first.documents += next.documents;
            first.done += next.done;
            first.failed += next.failed;
            first.timeout += next.timeout;
            first.truncated += next.truncated;
            first.mentions_new += next.mentions_new;
            first.mentions_updated += next.mentions_updated;
            first.mentions_retired += next.mentions_retired;
            first.suppressed += next.suppressed;
            first.judgements_unjudged += next.judgements_unjudged;
            first.judgements_unpublished += next.judgements_unpublished;
            first.tags_new += next.tags_new;
            first.tags_retired += next.tags_retired;
            first.interrupted |= next.interrupted;
            first.remaining = next.remaining;
            first.classify = next.classify.or(first.classify);
            first.unavailable = next.unavailable.or(first.unavailable);
            Some(first)
        }
        (Some(first), None) => Some(first),
        (None, next) => next,
    }
}

/// 结束前的口令提示（ADR-0036 D63 第 5 点）：`first` 是本次命令第一次消费运行的结果。本次有任务进了 `blocked`（`counts.blocked`）
/// 时经交互钩子问一次口令；给了就等同 `password add`（[`add_to_book`]：加入口令本、`blocked` 以新代次重排、审计记
/// `password_add`），再经 `resume` 接着消费（触发方式 `password`），直到钩子不再给口令（回车跳过；非交互的钩子总是这样）或不再有
/// 新的 `blocked`。几次运行的计数累加（`blocked` 取最后一次运行的：它是还在等口令的任务数，决定下一步建议；`op_id` 是第一次
/// 运行的）。接着的消费没有完成、口令本已满这些只给提示（与 `password add` 之后接着消费同一策略），不影响已经成功的命令。
#[cfg(test)]
fn finish_with_password(
    engine: &Engine,
    session: &ProjectSession,
    trigger: Trigger,
    first: QueueOutcome,
    resume: &mut dyn FnMut(Trigger) -> Result<QueueOutcome, ParseError>,
) -> (ParseSummary, Vec<String>) {
    let mut summary = summary_of(trigger, &first.parse);
    summary.extract = first.extract;
    let mut waiting = first.parse.counts.blocked;
    let mut notices = Vec::new();
    while waiting > 0 && offer_password(engine, session, waiting, &mut notices) {
        match resume(Trigger::Password) {
            Ok(later) => {
                waiting = later.parse.counts.blocked;
                absorb_run(&mut summary, &later);
            }
            Err(ParseError::Archived) => {
                // 规则同自动消费：登记之后复核发现项目被并发归档，全局链记 denied。
                if let Ok(runtime) = engine.runtime() {
                    let _ = archived_denied(&runtime, session);
                }
                break;
            }
            Err(error) => {
                notices.extend(auto_failure_notice(&error));
                break;
            }
        }
    }
    (summary, notices)
}

pub(super) fn offer_password(
    engine: &Engine,
    session: &ProjectSession,
    waiting: u64,
    notices: &mut Vec<String>,
) -> bool {
    let prompts = engine.parse_prompts(Default::default());
    let Some(secret) = prompts.ask_password(waiting) else {
        return false;
    };
    let added = add_to_book(session, &secret);
    drop(secret);
    match added {
        Ok(added) if added.added => true,
        Ok(_) => {
            notices.push("口令本里已经有这个口令：等待口令的文件都拿它试过，没有重新解析".into());
            false
        }
        Err(error) => {
            let mut message = format!(
                "口令没有加入，等待口令的任务没有重新解析：{}",
                error.message
            );
            if let Some(hint) = error.hint {
                message.push('；');
                message.push_str(&hint);
            }
            notices.push(message);
            false
        }
    }
}

fn parse_run(engine: &Engine, params: ParseRunParams) -> Result<Reply<ParseSummary>, CommandError> {
    if params.limit == Some(0) {
        return Err(CommandError::usage("--limit 至少为 1"));
    }
    if let Some(document) = &params.document
        && !params.resume_held
    {
        return Err(CommandError::usage(format!(
            "给了文档 {} 却没有加 --resume-held：只放回某棵树时要与 --resume-held 同用",
            if is_plain_id(document) {
                document
            } else {
                "ID"
            }
        )));
    }
    if params.invalidate_registered && !params.ocr_pending {
        return Err(CommandError::usage(
            "--invalidate-registered 要与 --ocr-pending 同用；重新解析一份资料用 doc reparse",
        ));
    }
    if params.ocr_pending && params.no_ocr {
        return Err(CommandError::usage(
            "--ocr-pending 是补做文字识别，不能与 --no-ocr 同用",
        ));
    }
    let (runtime, session) = write_session(engine, params.project.as_deref(), AuditAction::Parse)?;
    if params.ocr_pending && !ocr_config(engine, &runtime).enabled {
        return Err(CommandError::usage(
            "OCR 已在配置里关闭（ocr.enabled = false），补做之前先打开",
        )
        .with_hint("clairmap config set ocr.enabled true"));
    }
    // `--resume-held <文档>`：只放回那棵树（文档写法同 `doc show`；树根的容器或树里任一成员都行）。文档没有任何解析任务时
    // 没有可放回的，照常消费。
    let resume_root = match &params.document {
        Some(text) => {
            let document = resolve_document(&session, text)?;
            session
                .db
                .read(|view| jobs::root_task_of(view, &document))
                .map_err(|error| parse_failure(ParseError::Db(error)))?
        }
        None => None,
    };
    // `--retry-failed`、`--resume-held` 与 unsupported 的自动重排：消费运行之前的一个写事务（规范第 12.3、12.8 节；D51 第 6 点）。
    // 本切片没有任何族登记种类，不带 `--retry-failed` 时重排不可能做事，不开这个事务。
    let ocr = ocr_ready(
        ocr_config(engine, &runtime).enabled && !params.no_ocr,
        &runtime.locations,
        true,
    );
    let mut held = None;
    if params.retry_failed
        || params.resume_held
        || params.ocr_pending
        || parse::unsupported_requeue_possible()
    {
        let _requeued = requeue_write(&session, |tx| -> Result<u64, SqlError> {
            // 重试、补做与自动重排都会换掉还在用的旧一代：先过关口，和入队在同一个事务里。
            // 暂缓的（`--resume-held`）排上的时候已经过了关口，暂缓期间也算等着换掉，不再问一遍。
            let mut candidates: std::collections::BTreeSet<String> =
                jobs::unsuccessful_parses(&tx.query_view())?
                    .into_iter()
                    .collect();
            if params.ocr_pending {
                let pending = parse::ocr_pending(&tx.query_view())?;
                candidates.extend(pending.into_iter().map(|(document, _)| document));
            }
            let mut gate = Gate::new(&tx.query_view(), &candidates, None, ocr)?;
            let retried = if params.retry_failed {
                parse::retry_failed(tx, |doc| gate.admit(doc))?
            } else {
                0
            };
            let resumed = if params.resume_held {
                parse::resume_held(tx, resume_root.as_deref())?
            } else {
                0
            };
            // `--ocr-pending`（ADR-0037 D77 第 2 点）：OCR 被跳过的文档以新代次重新入队。
            let mut documents = Vec::new();
            let caught_up = if params.ocr_pending {
                let rows = parse::ocr_pending(&tx.query_view())?;
                documents.extend(rows.iter().map(|(doc, _)| doc.clone()));
                gate.consent(
                    &tx.query_view(),
                    &documents,
                    &Consent {
                        named: false,
                        // 没有模型时做了也认不出字，确认过也不做。
                        listed: params
                            .registered_confirmation
                            .as_deref()
                            .filter(|_| params.invalidate_registered && ocr == OcrReady::Ready),
                    },
                )?;
                parse::requeue_ocr_pending(tx, rows, |doc| gate.admit(doc))?
            } else {
                0
            };
            let unsupported = parse::requeue_all_unsupported(tx, u64::MAX, |doc| gate.admit(doc))?;
            held = gate.hold(&tx.query_view(), Batch::OcrPending(&documents))?;
            Ok(retried + resumed + caught_up + unsupported)
        })
        .map_err(|error| parse_failure(ParseError::Db(error.into())))?;
    }
    let trigger = if params.resume_held {
        Trigger::Resume
    } else {
        Trigger::Manual
    };
    finish_followup(
        engine,
        &runtime,
        &session,
        super::pipeline::Followup {
            until: params.until.unwrap_or_default(),
            trigger,
            no_ocr: params.no_ocr,
            parse_limit: params.limit.map(u64::from),
        },
        held,
    )
}

/// 消费运行之前的一次重新入队：单事务写，成功时记一条 `parse` 事件（`detail` 只有 `requeued`）；闭包失败时由写入口另开事务
/// 记一条 `failure`（`detail.error_class` 取自错误，LOG-003）。返回重新入队的个数。
pub(super) fn requeue_write<E: OpError>(
    session: &ProjectSession,
    body: impl FnOnce(&mut Tx<'_>) -> Result<u64, E>,
) -> Result<u64, WriteError<E>> {
    session.db.write(
        OpSpec::new(AuditAction::Parse, session.via).target(session.id.clone()),
        |tx| -> Result<u64, E> {
            let requeued = body(tx)?;
            tx.set_detail(AuditDetail::new().count("requeued", requeued));
            Ok(requeued)
        },
    )
}

/// `doc reparse` 的登记事务里的失败：任务已在运行（什么也不改；被拒的尝试照导入的互斥拒绝记 `op_conflict`），
/// 资料不能指定读法，或 SQL 失败。
enum RequeueError {
    /// 文档的解析任务已被认领（D201：选择不记下，也不新建一代）。
    Running,
    /// 指定了读法，而资料没有适用的出处。
    NotEligible,
    /// 资料上有人工处理过的实体，还没有得到确认。
    Registered(Box<RegisteredHold>),
    /// SQL 失败。
    Sql(SqlError),
}

impl From<SqlError> for RequeueError {
    fn from(error: SqlError) -> Self {
        Self::Sql(error)
    }
}

impl fmt::Display for RequeueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Running => f.write_str("文档的解析任务仍在进行中"),
            Self::NotEligible => f.write_str("资料不能指定读法"),
            Self::Registered(_) => f.write_str("资料上有人工处理过的实体，还没有得到确认"),
            Self::Sql(error) => write!(f, "重新入队失败：{error}"),
        }
    }
}

impl OpError for RequeueError {
    fn error_class(&self) -> &'static str {
        match self {
            Self::Running => "op_conflict",
            Self::NotEligible => "usage",
            Self::Registered(_) => "registered_entities",
            Self::Sql(error) => error.error_class(),
        }
    }
}

/// `doc reparse` 的登记结果。没做成的写入口已记一条 failure。
enum Requeued {
    /// 有任务可以消费：目标代次，与是否沿用还没认领的原任务。
    Queued(u32, bool),
    /// 任务已在运行。
    Running,
    /// 上面有人工处理过的实体，没有得到确认：什么都没改，选择也没有记下。
    Registered(Box<RegisteredHold>),
}

/// `doc reparse` 的登记：名单的判断、读法的选择与任务在同一个写事务里（D201），确认之后才登记的人不会漏过去。
/// 审计里的 `requeued` 是目标代次，沿用原任务时另记 `reused`。
fn reparse_requeue(
    session: &ProjectSession,
    document: &str,
    read_as: Option<ReadAs>,
    consent: &Consent<'_>,
    ocr: OcrReady,
) -> Result<Requeued, CommandError> {
    let queued = session.db.write(
        OpSpec::new(AuditAction::Parse, session.via).target(session.id.clone()),
        |tx| -> Result<(u32, bool), RequeueError> {
            let named = [document.to_owned()].into();
            let mut gate = Gate::new(&tx.query_view(), &named, read_as, ocr)?;
            gate.consent(&tx.query_view(), &[document.to_owned()], consent)?;
            gate.admit(document);
            let held = gate.hold(&tx.query_view(), Batch::None)?;
            let (generation, reused) = match ingest::reparse(tx, document, read_as)? {
                Reparse::Queued { generation, reused } => (generation, reused),
                Reparse::Running => return Err(RequeueError::Running),
                Reparse::NotEligible => return Err(RequeueError::NotEligible),
            };
            if let Some(held) = held {
                return Err(RequeueError::Registered(Box::new(held)));
            }
            let mut detail = AuditDetail::new().count("requeued", u64::from(generation));
            if reused {
                detail = detail.flag("reused", true);
            }
            if let Some(read_as) = read_as {
                detail = detail.label("read_as", read_as.as_str());
            }
            tx.set_detail(detail);
            Ok((generation, reused))
        },
    );
    match queued {
        Ok((generation, reused)) => Ok(Requeued::Queued(generation, reused)),
        Err(WriteError::Op(RequeueError::Running)) => Ok(Requeued::Running),
        Err(WriteError::Op(RequeueError::Registered(held))) => Ok(Requeued::Registered(held)),
        Err(WriteError::Op(RequeueError::NotEligible)) => Err(reading_not_eligible()),
        Err(WriteError::Op(RequeueError::Sql(error))) => {
            Err(parse_failure(ParseError::Db(error.into())))
        }
        Err(WriteError::Db(error)) => Err(parse_failure(ParseError::Db(error))),
        Err(WriteError::Audit(error) | WriteError::OpAndAudit { audit: error, .. }) => {
            Err(parse_failure(ParseError::Db(DbError::Audit(error))))
        }
    }
}

fn reading_not_eligible() -> CommandError {
    CommandError::usage("这份资料不能指定读法：只支持有 .txt 或无扩展名出处的文件")
        .with_hint("随手记与备用数据流不支持；其他文件按扩展名读，可用 clairmap doc show 查看")
}

/// 什么都没有解析的结果数据：不是冲突，也不是沙箱不可用。
fn idle_summary(trigger: Trigger) -> ParseSummary {
    let mut summary = not_started_summary(
        trigger,
        &ParseNotStarted {
            reason: NotStarted::Conflict,
            unprotected: Vec::new(),
        },
    );
    summary.conflict = false;
    summary
}

/// 消费运行的收尾（`parse run` / `doc reparse` 共用）：归档（登记之后复核发现）在全局链记 `denied`；成功的运行经结束前的口令提示
/// （`resume` 再跑一次消费运行）；失败的按 [`failure_reply`]。
fn finish_followup(
    engine: &Engine,
    runtime: &Runtime,
    session: &ProjectSession,
    params: super::pipeline::Followup,
    held: Option<RegisteredHold>,
) -> Result<Reply<ParseSummary>, CommandError> {
    use clairmap_contracts::pipeline::{PipelineSegment, SegmentState};
    let result = super::pipeline::follow(engine, runtime, session, &params)?;
    if let Some(error) = result.parse_error {
        if let ParseError::Archived = error {
            return Err(archived_denied(runtime, session));
        }
        return failure_reply(engine, params.trigger, error);
    }
    if result
        .run
        .segments
        .iter()
        .any(|s| s.segment == PipelineSegment::Parse && s.state == SegmentState::WaitingLock)
    {
        return Ok(not_started_reply(params.trigger, ParseError::Conflict));
    }
    let mut summary = result.parse.unwrap_or_else(|| idle_summary(params.trigger));
    let mut run = result.run;
    let loss = run.registered_loss.take();
    summary.pipeline = Some(run);
    let error = held.as_ref().map(registered::partial);
    summary.registered_loss = registered::with_hold(loss, held, &session.id);
    if let Some(loss) = &mut summary.registered_loss {
        registered::redact(engine, loss);
    }
    Ok(match error {
        Some(error) => Reply::failed(summary, error),
        None => Reply::ok(summary),
    })
}

fn parse_status(engine: &Engine, params: ParseStatusParams) -> Result<ParseStatus, CommandError> {
    let limit = match params.limit {
        None => 100,
        Some(0) => return Err(CommandError::usage("条数必须大于 0")),
        Some(count) if count > 10_000 => {
            return Err(CommandError::usage("条数超过上限 10000"));
        }
        Some(count) => count,
    };
    let (_runtime, session) = read_session(engine, params.project.as_deref())?;
    let page = params.failed.then_some((params.offset.unwrap_or(0), limit));
    let mut status = session
        .db
        .read(|view| parse::status_report(view, page))
        .map_err(|error| parse_failure(ParseError::Db(error)))?;
    status.running = session
        .db
        .live_op_targets(AuditAction::Parse)
        .map(|targets| !targets.is_empty())
        .unwrap_or(false);
    Ok(status)
}

/// `parse clear-cache`（ADR-0038 D86 第 4 点）：一个写事务删掉本项目 `prs_ocr_cache` 的全部行，经审计写入口记一条
/// `ocr_cache_clear`（`detail` 只有 `removed`：删掉的项数；没有文档、图片与识别出的文字）。缓存只是加速，清空不改任何
/// 解析结果；之后重新解析的图片重新识别并重新写入缓存。事务失败时写入口另记一条 `failure`（LOG-003）。
fn parse_clear_cache(
    engine: &Engine,
    params: ParseClearCacheParams,
) -> Result<Reply<ParseCacheCleared>, CommandError> {
    let (_runtime, session) = write_session(
        engine,
        params.project.as_deref(),
        AuditAction::OcrCacheClear,
    )?;
    let removed = session
        .db
        .write(
            OpSpec::new(AuditAction::OcrCacheClear, session.via).target(session.id.clone()),
            |tx| -> Result<u64, SqlError> {
                let removed = parse::clear_ocr_cache(tx)?;
                tx.set_detail(AuditDetail::new().count("removed", removed));
                Ok(removed)
            },
        )
        .map_err(|error| parse_failure(ParseError::Db(error.into())))?;
    Ok(Reply::ok(ParseCacheCleared { removed }))
}

/// 资料正在解析：什么都没改，写明等它结束后照抄哪条命令。
fn reparse_running(
    session: &ProjectSession,
    document: String,
    params: &DocReparseParams,
) -> Reply<ParseSummary> {
    // 带结果数据的失败（`conflict` 为真）；被拒的尝试已在项目链记一条 `op_conflict` 的 failure。
    let mut reply = not_started_reply(Trigger::Reparse, ParseError::Conflict);
    if let Some(error) = reply.error.as_mut() {
        error.message = if params.read_as.is_some() {
            "这份资料正在解析，读法的选择没有记下，也没有新建一代"
        } else {
            "这份资料正在解析，没有新建一代"
        }
        .to_string();
        let read_as = params
            .read_as
            .map(|value| format!(" --read-as {}", value.as_str()))
            .unwrap_or_default();
        let until = params.until.map(until_option).unwrap_or_default();
        error.hint = Some(format!(
            "等当前解析结束后再执行：clairmap doc reparse {document}{read_as} --project {}{until}",
            session.id
        ));
    }
    if let Some(summary) = reply.data.as_mut() {
        summary.read_as = Some(not_registered(
            session,
            document,
            params.read_as,
            Some(jobs::TaskState::Running),
        ));
    }
    reply
}

/// 没有登记成的读法回执；`state` 是挡住它的那个任务的状态。
fn not_registered(
    session: &ProjectSession,
    document_id: String,
    requested: Option<ReadAs>,
    state: Option<jobs::TaskState>,
) -> ParseRunReadAs {
    ParseRunReadAs {
        project: session.id.clone(),
        document_id,
        requested,
        registered: false,
        generation: None,
        reused: false,
        state: state.map(|state| state.as_str().to_string()),
        applied: false,
        reason: None,
        detected: None,
        table_content: None,
        partial: false,
        over_limit: None,
    }
}

fn doc_reparse(
    engine: &Engine,
    params: DocReparseParams,
) -> Result<Reply<ParseSummary>, CommandError> {
    let (runtime, session) = write_session(engine, params.project.as_deref(), AuditAction::Parse)?;
    // 还没认领的任务沿用原代次，其余代次加一入队；已在运行的报冲突（规范第 12.8 节、D201）。
    let document = resolve_document(&session, &params.document)?;
    let consent = Consent {
        named: params.invalidate_registered,
        listed: params.registered_confirmation.as_deref(),
    };
    let ocr = ocr_ready(
        ocr_config(engine, &runtime).enabled,
        &runtime.locations,
        true,
    );
    if params.list_registered {
        if params.invalidate_registered || params.registered_confirmation.is_some() {
            return Err(CommandError::usage(
                "--list-registered 只列名单，不能与确认参数同用",
            ));
        }
        // 真做会被拒的，只列也照样拒，不给用不上的名单与代号。
        let (refused, held) = session
            .db
            .read(|view| {
                let refused = ingest::reparse_refused(view, &document, params.read_as)?;
                let held = if refused.is_none() {
                    registered::preview(view, std::slice::from_ref(&document), params.read_as, ocr)?
                } else {
                    None
                };
                Ok((refused, held))
            })
            .map_err(|error| parse_failure(ParseError::Db(error)))?;
        match refused {
            Some(Reparse::NotEligible) => return Err(reading_not_eligible()),
            Some(_) => return Ok(reparse_running(&session, document, &params)),
            None => {}
        }
        let mut summary = idle_summary(Trigger::Reparse);
        summary.registered_loss = registered::with_hold(None, held, &session.id);
        if let Some(loss) = &mut summary.registered_loss {
            registered::redact(engine, loss);
        }
        summary.read_as = Some(not_registered(&session, document, params.read_as, None));
        return Ok(Reply::ok(summary));
    }
    let queued = reparse_requeue(&session, &document, params.read_as, &consent, ocr)?;
    let (generation, reused) = match queued {
        Requeued::Queued(generation, reused) => (generation, reused),
        Requeued::Running => return Ok(reparse_running(&session, document, &params)),
        Requeued::Registered(held) => {
            let error = registered::refused(&held);
            let mut summary = idle_summary(Trigger::Reparse);
            summary.registered_loss = registered::with_hold(None, Some(*held), &session.id);
            if let Some(loss) = &mut summary.registered_loss {
                registered::redact(engine, loss);
            }
            summary.read_as = Some(not_registered(&session, document, params.read_as, None));
            return Ok(Reply::failed(summary, error));
        }
    };
    let mut reply = finish_followup(
        engine,
        &runtime,
        &session,
        super::pipeline::Followup {
            until: params.until.unwrap_or_default(),
            trigger: Trigger::Reparse,
            no_ocr: false,
            parse_limit: None,
        },
        None,
    )?;
    if let Some(summary) = reply.data.as_mut() {
        let receipt = session
            .db
            .read(|view| {
                ingest::read_as_report::reparse_receipt(
                    view,
                    &session.id,
                    &document,
                    params.read_as,
                    generation,
                    reused,
                )
            })
            .map_err(|error| parse_failure(ParseError::Db(error)))?;
        summary.read_as = Some(receipt);
    }
    Ok(reply)
}

/// 命令里的 ` --until <段>`；写进给用户照抄的命令。
pub(super) fn until_option(until: clairmap_contracts::pipeline::PipelineUntil) -> String {
    crate::infra::db::enum_text(&until)
        .map(|until| format!(" --until {until}"))
        .unwrap_or_default()
}

/// 文档 ID 或前缀 → 完整 ID（规则同 `doc show`；含糊时 `CONFLICT` 并列出候选）。只插值 ID。
pub(super) fn resolve_document(
    session: &ProjectSession,
    text: &str,
) -> Result<String, CommandError> {
    let params = clairmap_contracts::ingest::DocShowParams {
        document: text.to_string(),
        project: None,
        content: false,
        limit: None,
        offset: None,
    };
    let detail = crate::modules::ingest::document_detail(session, &params).map_err(ingest_error)?;
    Ok(detail.document.document_id)
}

// ---------------------------------------------------------------------------------------------
// 下一步建议（PLT-018）：只插值 ID；解析的结果数据里没有可插值的 ID，所以只有固定文字
// ---------------------------------------------------------------------------------------------

/// `parse status --failed` 的建议文字（D55 第 3 点；有失败、等待条件的文档时）。
const FAILED_STEP: &str = "clairmap parse status --failed  # 查看失败的文档与原因";

/// `parse run` / `doc reparse` 的下一步建议：没有开始（沙箱拒绝）→ `doctor`；已有运行或任务仍在排队 → `parse status`；
/// 有失败或等待条件的文档 → `parse status --failed`；因 `--limit` 停下且队列不空 → 再运行一次。
pub(super) fn parse_next_steps(data: &Value) -> Vec<String> {
    parse_steps_of(data.get("parse").unwrap_or(data))
}

/// 结果数据里的 `parse` 对象（`import` / `note add` 的 `parse` 字段，或 `parse run` / `doc reparse` 的整份输出）给出的建议。
fn parse_steps_of(parse: &Value) -> Vec<String> {
    let count = |name: &str| parse.get(name).and_then(Value::as_u64).unwrap_or(0);
    let flag = |name: &str| parse.get(name).and_then(Value::as_bool).unwrap_or(false);
    let mut steps = Vec::new();
    if flag("parse_unavailable") {
        steps.push(
            "clairmap doctor  # 文件解析没有开始：查看沙箱不可用的原因与修复建议，修好后运行 clairmap parse run".to_string(),
        );
    } else if flag("conflict") {
        steps.push(
            "clairmap parse status  # 查看解析队列：最新的任务仍在排队，或已有一个解析运行在进行"
                .to_string(),
        );
    }
    if count("failed") > 0 {
        steps.push(format!(
            "{FAILED_STEP}；修好后运行 clairmap parse run --retry-failed"
        ));
    } else if count("blocked") > 0 {
        // D63 第 5 点：非交互时没有提示输入口令，下一步建议 `password add`。
        steps.push(blocked_step(count("blocked")));
    }
    if count("held") > 0 {
        steps.push(held_step(count("held")));
    }
    if flag("limit_reached") {
        steps.push("clairmap parse run  # 队列里还有任务，再运行一次继续".to_string());
    }
    steps
}

/// 等待口令的下一步建议（解析结果与 `parse status` 共用；D63 第 5 点、D68 第 4 点）。
fn blocked_step(waiting: u64) -> String {
    format!("clairmap password add  # {waiting} 个加密文件等待口令；补上后自动重新入队解析")
}

/// 已暂缓的下一步建议（解析结果与 `parse status` 共用；D68 第 4、5 点）。
fn held_step(held: u64) -> String {
    format!(
        "clairmap parse run --resume-held  # {held} 个任务已暂缓（长树的预计耗时超过阈值），放回队列接着处理"
    )
}

/// `parse status` 的下一步建议（D68 第 4 点）：等待口令 → `password add`；已暂缓 → `parse run --resume-held`；有超出安全上限的
/// 文档而这次没有带 `--failed` → `parse status --failed` 看是哪些文档。只有计数，不插值 ID。
fn status_next_steps(data: &Value) -> Vec<String> {
    let count = |name: &str| data.get(name).and_then(Value::as_u64).unwrap_or(0);
    let mut steps = Vec::new();
    if count("awaiting_credentials") > 0 {
        steps.push(blocked_step(count("awaiting_credentials")));
    }
    if count("held") > 0 {
        steps.push(held_step(count("held")));
    }
    let listed = data.get("failed").is_some_and(|failed| !failed.is_null());
    if !listed && count("over_limit") > 0 {
        steps.push(
            "clairmap parse status --failed  # 查看超出展开安全上限的文档（拆开或减小后再导入）"
                .to_string(),
        );
    }
    steps
}

/// `import` / `note add` 的结果数据里的 `parse` 对象给出的建议（没有 `parse` 对象，或没有可建议的时为空）。
pub(super) fn parse_steps_in(data: &Value) -> Vec<String> {
    data.get("parse")
        .filter(|parse| parse.is_object())
        .map(parse_steps_of)
        .unwrap_or_default()
}

#[cfg(test)]
mod doc_tests {
    //! 轨道 V：`doc show` 的解析摘要、处理链、内容页与 `doc list` 的解析状态（PRV-001、PRV-002 的核心一侧、LOG-005）。
    //!
    //! 数据经冻结的写接口造：任务由导入入队（`--no-parse`），尝试记录经 `jobs::claim_next` / `jobs::finish_with_budget`，
    //! 结果经 `parse::commit_staged` / `parse::commit_unsupported`——与消费循环提交时走的是同一条路，不直接写 SQL。

    use std::collections::BTreeSet;

    use clairmap_contracts::common::Span;
    use clairmap_contracts::config::SandboxLevel;
    use clairmap_contracts::ingest::{DocumentDetail, DocumentList};
    use clairmap_contracts::ir::{
        BlockKind, HiddenReason, Locator, ParserInfo, TextEncoding, TextOrigin,
    };
    use clairmap_contracts::parse_cmd::{ParseStatus, codes};
    use clairmap_contracts::project::ProjectStats;
    use clairmap_contracts::system::LevelAssessment;
    use clairmap_contracts::worker::{
        AttemptResult, DoneStats, MagicFamily, Missing, Reason, WorkerKind,
    };
    use serde_json::{Value, json};

    use super::*;
    use crate::infra::jobs::{self, Claimed, TreeBudget};
    use crate::infra::sandbox::validate::{AcceptedBlock, AcceptedHead};
    use crate::infra::sandbox::{AttemptExit, AttemptOutcome, ExitKind, StagedBlocks, StagedIr};
    use crate::runtime::test_support::Env;

    #[path = "reparse_changed_tests.rs"]
    mod reparse_changed_tests;

    const OP_ID: &str = "0190bbbb-0000-7000-8000-000000000001";

    fn ok<T: serde::de::DeserializeOwned>(engine: &Engine, name: &str, params: Value) -> T {
        let reply = engine
            .run_command(name, params)
            .unwrap_or_else(|error| panic!("{name} 应成功：{error}"));
        assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
        serde_json::from_value(reply.data).expect("输出符合契约")
    }

    #[test]
    fn acc_413_empty_project_has_read_only_reparse_changed_preview() {
        let env = Env::new();
        let engine = env.engine();
        let result: Value = ok(&engine, "doc.reparse-changed", json!({"preview": true}));
        assert_eq!(result["summary"]["eligible"], 0);
        assert_eq!(result["documents"], json!([]));
        let status: Value = ok(&engine, "pipeline.status", json!({}));
        assert!(status.get("reparse_changed").is_none());
    }

    /// 导入一个文件（不接着解析；任务随入库入队），返回文档 ID。
    fn import(env: &Env, engine: &Engine, name: &str, body: &str) -> String {
        let path = env.root().join("资料").join(name);
        std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
        std::fs::write(&path, body).expect("写文件");
        let report: Value = ok(
            engine,
            "import",
            json!({ "paths": [path.display().to_string()], "no_parse": true }),
        );
        report["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID")
            .to_string()
    }

    /// 认领队列里的下一个任务（消费运行做的事）。
    fn claim(engine: &Engine) -> Claimed {
        let (_runtime, session) = write_session(engine, None, AuditAction::Parse).expect("会话");
        session
            .db
            .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
                jobs::claim_next(tx, OP_ID, &BTreeSet::new())
            })
            .expect("认领事务")
            .expect("队列里有任务")
    }

    /// 结束一次尝试：任务迁移与 IR 落库在同一个写事务里（消费循环的提交路径）。
    fn settle(
        engine: &Engine,
        claimed: &Claimed,
        outcome: &AttemptOutcome,
        ir: Option<StagedIr<'_>>,
    ) {
        let (_runtime, session) = write_session(engine, None, AuditAction::Parse).expect("会话");
        session
            .db
            .write(
                OpSpec::new(AuditAction::Parse, session.via),
                |tx| -> Result<(), crate::infra::db::SqlError> {
                    let finished =
                        jobs::finish_with_budget(tx, claimed, outcome, TreeBudget::ABSOLUTE)?;
                    assert!(
                        matches!(finished, jobs::Finished::Committed { .. }),
                        "条件提交应成立：{finished:?}"
                    );
                    if let Some(mut ir) = ir {
                        parse::commit_staged(tx, claimed, outcome, &mut ir)?;
                    }
                    Ok(())
                },
            )
            .expect("提交事务");
    }

    /// 一次成功的尝试：文本种类、`clairmap.text@1`、L2（缺 cgroup）、12 ms。
    fn done_outcome() -> AttemptOutcome {
        let mut outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        outcome.level = Some(LevelAssessment {
            level: SandboxLevel::L2,
            missing: vec![Missing::Cgroup],
        });
        outcome.worker_kind = Some(WorkerKind::Text);
        outcome.worker_version = Some("0.1.0".into());
        outcome.parser = Some(ParserInfo {
            id: "clairmap.text".into(),
            version: "1".into(),
        });
        outcome.duration_ms = Some(12);
        outcome.exit = Some(AttemptExit {
            kind: ExitKind::Exited,
            code: Some(0),
        });
        outcome
    }

    fn failed_outcome(reason: Reason) -> AttemptOutcome {
        let mut outcome = AttemptOutcome::bare(AttemptResult::Failed, Some(reason));
        outcome.level = Some(LevelAssessment {
            level: SandboxLevel::L2,
            missing: Vec::new(),
        });
        outcome.worker_kind = Some(WorkerKind::Text);
        outcome.duration_ms = Some(3);
        outcome
    }

    fn unsupported_outcome() -> AttemptOutcome {
        let mut outcome = AttemptOutcome::bare(AttemptResult::Unsupported, None);
        outcome.level = Some(LevelAssessment {
            level: SandboxLevel::L2,
            missing: Vec::new(),
        });
        outcome.worker_kind = Some(WorkerKind::Text);
        outcome.duration_ms = Some(1);
        outcome
    }

    fn accepted(
        index: u32,
        kind: BlockKind,
        text: &str,
        line: u32,
        hidden: Option<HiddenReason>,
        origin: TextOrigin,
    ) -> AcceptedBlock {
        AcceptedBlock {
            index,
            id: format!("blk_{index:03x}{}", "0".repeat(29)),
            parent: None,
            kind,
            text: text.to_string(),
            locator: Locator {
                line_start: Some(line),
                line_end: Some(line),
                source_span: Some(Span {
                    start: 0,
                    end: text.len() as u32,
                }),
                ..Locator::default()
            },
            hidden,
            origin,
            confidence: None,
        }
    }

    /// 一份内存里的 IR：段落、2×1 的表格（两个单元格）、一个隐藏的字符串兜底块。
    fn ir(blocks: Vec<AcceptedBlock>) -> StagedIr<'static> {
        StagedIr {
            head: AcceptedHead {
                sha256: "00".repeat(32),
                size: 100,
                detected: "text".into(),
                declared_extension: Some("txt".into()),
                extension_mismatch: false,
                encoding: Some(TextEncoding::Utf8),
                parser: ParserInfo {
                    id: "clairmap.text".into(),
                    version: "1".into(),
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
        }
    }

    fn sample_blocks(prefix: &str) -> Vec<AcceptedBlock> {
        let mut cell = accepted(
            2,
            BlockKind::TableCell {
                row: 0,
                column: 0,
                row_span: 1,
                col_span: 1,
            },
            "单元格",
            3,
            None,
            TextOrigin::Native,
        );
        cell.parent = Some(1);
        let mut blocks = vec![
            accepted(
                0,
                BlockKind::Paragraph,
                "第一段\n第二段",
                1,
                None,
                TextOrigin::Native,
            ),
            accepted(
                1,
                BlockKind::Table {
                    rows: 2,
                    columns: 1,
                },
                "",
                3,
                None,
                TextOrigin::Native,
            ),
            cell,
            accepted(
                3,
                BlockKind::Paragraph,
                "隐藏的字符串",
                5,
                Some(HiddenReason::Text),
                TextOrigin::Strings,
            ),
        ];
        // 块 ID 以 `prefix` 开头：哪一代的块一眼看得出。
        for (index, block) in blocks.iter_mut().enumerate() {
            block.id = format!(
                "blk_{prefix}{}",
                index.to_string().repeat(32 - prefix.len())
            );
        }
        blocks
    }

    // REQ: LOG-005（任一文档都能查到完整处理链：导入时间与各代次各次尝试）
    // REQ: PRV-001（doc show --content 按块翻页，缺省 200）
    #[test]
    fn log_005_doc_show_lists_the_chain_and_pages_content() {
        let env = Env::new();
        let engine = env.engine();
        let doc = import(&env, &engine, "甲.txt", "第一段\n\n第二段\n");

        // 导入之后：任务在队列里、没有尝试记录——doc list 是 pending；doc show 的处理链只有导入时间，没有内容。
        let list: DocumentList = ok(&engine, "doc.list", json!({}));
        assert_eq!(
            list.documents[0].parse_status.as_deref(),
            Some(codes::doc_parse::PENDING)
        );
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true }),
        );
        assert!(detail.parse.is_none(), "还没有结果行");
        let chain = detail.chain.expect("入过队就有处理链");
        assert_eq!(
            chain.imported_at,
            detail
                .first_provenance
                .as_ref()
                .expect("首次出处")
                .imported_at
        );
        assert!(chain.attempts.is_empty(), "排队中没有尝试记录");
        assert!(detail.content.is_none(), "排队中没有内容");

        // 第 0 代成功：摘要、一条尝试记录、内容页。
        let claimed = claim(&engine);
        assert_eq!(claimed.subject_id, doc);
        let outcome = done_outcome();
        settle(&engine, &claimed, &outcome, Some(ir(sample_blocks("a"))));
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true, "limit": 2 }),
        );
        let parse = detail.parse.as_ref().expect("摘要");
        assert_eq!(parse.generation, 0);
        assert_eq!(parse.state, codes::result::CURRENT);
        assert_eq!(
            (
                parse.parser_id.as_deref(),
                parse.parser_version.as_deref(),
                parse.detected.as_deref(),
                parse.encoding,
                parse.declared_extension.as_deref(),
                parse.extension_mismatch,
                parse.blocks,
                parse.task_state.as_str(),
                parse.failure_reason,
            ),
            (
                Some("clairmap.text"),
                Some("1"),
                Some("text"),
                Some(TextEncoding::Utf8),
                Some("txt"),
                false,
                4,
                "done",
                None,
            )
        );
        assert_eq!(parse.task_id.as_deref(), Some(claimed.task_id.as_str()));
        let chain = detail.chain.expect("处理链");
        assert_eq!(chain.attempts.len(), 1);
        let attempt = &chain.attempts[0];
        assert_eq!(
            (
                attempt.task_id.as_str(),
                attempt.generation,
                attempt.ordinal,
                attempt.result,
                attempt.reason,
                attempt.worker_kind.clone(),
                attempt.parser_id.as_deref(),
                attempt.parser_version.as_deref(),
                attempt.duration_ms,
                attempt.sandbox_level.as_deref(),
                attempt.missing.clone(),
                attempt.ended_at.is_some(),
            ),
            (
                claimed.task_id.as_str(),
                0,
                1,
                AttemptResult::Done,
                None,
                Some(WorkerKind::Text),
                Some("clairmap.text"),
                Some("1"),
                Some(12),
                Some("L2"),
                vec![Missing::Cgroup],
                true,
            )
        );
        // 内容页：按块翻页，--limit 2 只给前两块；定位、隐藏与来源随块给出。
        let page = detail.content.as_ref().expect("内容页");
        assert_eq!(
            (
                page.generation,
                page.page.offset,
                page.page.limit,
                page.page.total,
                page.blocks.len()
            ),
            (0, 0, 2, 4, 2)
        );
        assert!(page.blocks[0].kind == BlockKind::Paragraph);
        assert_eq!(
            (
                page.blocks[0].locator.line_start,
                page.blocks[0].locator.line_end
            ),
            (Some(1), Some(1))
        );
        assert!(page.blocks[0].hidden.is_none() && page.blocks[0].origin == TextOrigin::Native);
        assert!(
            page.blocks[1].kind
                == BlockKind::Table {
                    rows: 2,
                    columns: 1
                }
        );
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true, "offset": 2, "limit": 2 }),
        );
        let page = detail.content.as_ref().expect("内容页");
        assert_eq!(
            (page.page.offset, page.blocks.len(), page.page.total),
            (2, 2, 4)
        );
        assert!(matches!(
            page.blocks[0].kind,
            BlockKind::TableCell {
                row: 0,
                column: 0,
                ..
            }
        ));
        assert_eq!(page.blocks[1].hidden, Some(HiddenReason::Text));
        assert_eq!(page.blocks[1].origin, TextOrigin::Strings);
        // 越界的页：空页，总数仍给出。
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true, "offset": 4, "limit": 2 }),
        );
        let page = detail.content.as_ref().expect("内容页");
        assert!(page.blocks.is_empty() && page.page.total == 4);
        // --limit 钳制到 1..=10000（缺省 200）。
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true }),
        );
        assert_eq!(detail.content.as_ref().expect("内容页").page.limit, 200);
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true, "limit": 0 }),
        );
        let page = detail.content.as_ref().expect("内容页");
        assert_eq!((page.page.limit, page.blocks.len()), (1, 1));
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true, "limit": 50_000 }),
        );
        assert_eq!(detail.content.as_ref().expect("内容页").page.limit, 10_000);
        // 不带 --content：不取块。
        let detail: DocumentDetail = ok(&engine, "doc.show", json!({ "document": doc }));
        assert!(detail.content.is_none() && detail.parse.is_some() && detail.chain.is_some());
        // doc list：已解析。
        let list: DocumentList = ok(&engine, "doc.list", json!({}));
        assert_eq!(
            list.documents[0].parse_status.as_deref(),
            Some(codes::doc_parse::PARSED)
        );

        // 第 1 代失败：结果行仍是第 0 代（生效），任务状态 failed、原因 parse_error；处理链两条；内容页仍可取。
        let (_runtime, session) = write_session(&engine, None, AuditAction::Parse).expect("会话");
        let generation = session
            .db
            .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
                parse::requeue_document(tx, &doc)
            })
            .expect("入队事务")
            .expect("新建一代");
        assert_eq!(generation, 1);
        drop(session);
        let claimed = claim(&engine);
        assert_eq!(claimed.generation, 1);
        settle(&engine, &claimed, &failed_outcome(Reason::ParseError), None);
        let list: DocumentList = ok(&engine, "doc.list", json!({}));
        assert_eq!(
            list.documents[0].parse_status.as_deref(),
            Some(codes::doc_parse::FAILED)
        );
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true }),
        );
        let parse = detail.parse.as_ref().expect("摘要");
        assert_eq!(
            (parse.generation, parse.state.as_str()),
            (0, codes::result::CURRENT)
        );
        assert_eq!(
            (parse.task_state.as_str(), parse.failure_reason),
            ("failed", Some(Reason::ParseError))
        );
        assert!(detail.content.is_some(), "旧结果继续生效");
        let chain = detail.chain.expect("处理链");
        assert_eq!(chain.attempts.len(), 2);
        assert_eq!(
            (
                chain.attempts[1].generation,
                chain.attempts[1].result,
                chain.attempts[1].reason,
                chain.attempts[1].parser_id.as_deref(),
            ),
            (1, AttemptResult::Failed, Some(Reason::ParseError), None)
        );

        // 第 2 代成功：第 0 代被取代、块删掉；内容页是第 2 代的；处理链三条。
        let (_runtime, session) = write_session(&engine, None, AuditAction::Parse).expect("会话");
        session
            .db
            .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
                parse::requeue_document(tx, &doc)
            })
            .expect("入队事务")
            .expect("新建一代");
        drop(session);
        let claimed = claim(&engine);
        assert_eq!(claimed.generation, 2);
        settle(
            &engine,
            &claimed,
            &done_outcome(),
            Some(ir(sample_blocks("b"))),
        );
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true }),
        );
        let parse = detail.parse.as_ref().expect("摘要");
        assert_eq!(
            (
                parse.generation,
                parse.state.as_str(),
                parse.task_state.as_str()
            ),
            (2, codes::result::CURRENT, "done")
        );
        let page = detail.content.as_ref().expect("内容页");
        assert_eq!(
            (page.generation, page.page.total as usize, page.blocks.len()),
            (2, 4, 4)
        );
        assert!(page.blocks[0].id.starts_with("blk_b"));
        assert_eq!(detail.chain.expect("处理链").attempts.len(), 3);
    }

    // REQ: LOG-005（暂不支持的文档也有处理链）；D51 第 5 点（doc show 说“识别为 X，当前版本还不能解析”）
    #[test]
    fn log_005_unsupported_document_has_a_summary_without_content() {
        let env = Env::new();
        let engine = env.engine();
        let doc = import(&env, &engine, "乙.txt", "%PDF-1.7 伪 PDF");
        let claimed = claim(&engine);
        assert_eq!(claimed.subject_id, doc);
        let outcome = unsupported_outcome();
        let (_runtime, session) = write_session(&engine, None, AuditAction::Parse).expect("会话");
        session
            .db
            .write(
                OpSpec::new(AuditAction::Parse, session.via),
                |tx| -> Result<(), crate::infra::db::SqlError> {
                    let finished =
                        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
                    assert!(matches!(finished, jobs::Finished::Committed { .. }));
                    parse::commit_unsupported(tx, &claimed, &outcome, MagicFamily::Pdf, Some("txt"))
                },
            )
            .expect("提交事务");
        drop(session);
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true }),
        );
        let parse = detail.parse.as_ref().expect("摘要");
        assert_eq!(parse.state, codes::result::UNSUPPORTED);
        assert_eq!(
            (
                parse.detected.as_deref(),
                parse.declared_extension.as_deref(),
                parse.extension_mismatch,
                parse.parser_id.clone(),
                parse.blocks,
                parse.task_state.as_str(),
            ),
            (Some("pdf"), Some("txt"), true, None, 0, "unsupported")
        );
        assert!(detail.content.is_none(), "暂不支持没有内容");
        let chain = detail.chain.expect("处理链");
        assert_eq!(chain.attempts.len(), 1);
        assert_eq!(chain.attempts[0].result, AttemptResult::Unsupported);
        let list: DocumentList = ok(&engine, "doc.list", json!({}));
        assert_eq!(
            list.documents[0].parse_status.as_deref(),
            Some(codes::doc_parse::UNSUPPORTED)
        );
    }

    // REQ: PRV-002（核心一侧：--json 输出原文，不做转义；转义是适配层的事）
    #[test]
    fn prv_002_content_page_carries_raw_text_for_json() {
        let env = Env::new();
        let engine = env.engine();
        let doc = import(&env, &engine, "丙.txt", "x");
        let claimed = claim(&engine);
        let mut blocks = sample_blocks("c");
        blocks[0].text = "\u{1B}[31m红\u{202E}\n第二行".into();
        settle(&engine, &claimed, &done_outcome(), Some(ir(blocks)));
        let detail: DocumentDetail = ok(
            &engine,
            "doc.show",
            json!({ "document": doc, "content": true }),
        );
        let page = detail.content.as_ref().expect("内容页");
        let raw: Value = serde_json::to_value(&page.blocks[0]).expect("序列化");
        assert_eq!(raw["text"], "\u{1B}[31m红\u{202E}\n第二行", "JSON 输出原文");
    }

    // REQ: ARC-007（界面要的筛选与统计改的是统一的命令定义，CLI 同样得到；ADR-0043 D136）
    #[test]
    fn arc_007_doc_list_filters_by_parse_state_and_project_stats_counts_them() {
        let env = Env::new();
        let engine = env.engine();
        let docs = [
            import(&env, &engine, "甲.txt", "甲的正文"),
            import(&env, &engine, "乙.txt", "乙的正文"),
            import(&env, &engine, "丙.txt", "丙的正文"),
        ];
        // 认领两个：一个失败、一个暂不支持；剩下的仍在队列里（pending）。
        let first = claim(&engine);
        settle(&engine, &first, &failed_outcome(Reason::ParseError), None);
        let second = claim(&engine);
        settle(&engine, &second, &unsupported_outcome(), None);
        let failed = first.subject_id.clone();
        let unsupported = second.subject_id.clone();
        let pending: Vec<&String> = docs
            .iter()
            .filter(|doc| **doc != failed && **doc != unsupported)
            .collect();
        assert_eq!(pending.len(), 1);

        let ids = |list: &DocumentList| -> Vec<String> {
            list.documents
                .iter()
                .map(|document| document.document_id.clone())
                .collect()
        };
        let list: DocumentList = ok(&engine, "doc.list", json!({ "status": ["failed"] }));
        assert_eq!(ids(&list), vec![failed.clone()]);
        assert_eq!(list.page.total, 1);
        assert_eq!(
            list.documents[0].parse_status.as_deref(),
            Some(codes::doc_parse::FAILED)
        );
        let list: DocumentList = ok(
            &engine,
            "doc.list",
            json!({ "status": ["failed", "unsupported"], "limit": 1, "offset": 1 }),
        );
        assert_eq!(list.page.total, 2, "总数是过滤后的数");
        assert_eq!(list.documents.len(), 1, "过滤之后再分页");
        let list: DocumentList = ok(&engine, "doc.list", json!({ "status": ["pending"] }));
        assert_eq!(ids(&list), vec![(*pending[0]).clone()]);
        let list: DocumentList = ok(&engine, "doc.list", json!({ "status": ["none"] }));
        assert_eq!(list.page.total, 0, "导入时都入了队");
        // 与别的筛选取交集：失败的那份的名字。
        let name = list_name(&engine, &failed);
        let list: DocumentList = ok(
            &engine,
            "doc.list",
            json!({ "status": ["failed", "pending"], "name": name }),
        );
        assert_eq!(ids(&list), vec![failed.clone()]);

        let stats: clairmap_contracts::project::ProjectStats =
            ok(&engine, "project.stats", json!({}));
        assert_eq!((stats.documents, stats.files, stats.notes), (3, 3, 0));
        assert_eq!(stats.batches, 3);
        let count = |state: &str| {
            stats
                .parse
                .iter()
                .find(|entry| entry.state == state)
                .map(|entry| entry.count)
        };
        assert_eq!(count("failed"), Some(1));
        assert_eq!(count("unsupported"), Some(1));
        assert_eq!(count("pending"), Some(1));
        assert_eq!(count("parsed"), Some(0), "数为 0 的也列出");
        assert_eq!(count("none"), Some(0));
        assert_eq!(stats.attention.parse_failed, 1);
        assert_eq!(
            (stats.attention.awaiting_password, stats.attention.held),
            (0, 0)
        );
    }

    #[test]
    fn nte_003_log_005_retiring_documents_keeps_only_the_genuine_parse_failure() {
        let env = Env::new();
        let engine = env.engine();
        let failed_file = import(&env, &engine, "失败.txt", "实际尝试失败的资料");
        let task = claim(&engine);
        assert_eq!(task.subject_id, failed_file);
        settle(&engine, &task, &failed_outcome(Reason::ParseError), None);
        let deleted_file = import(&env, &engine, "删除.txt", "等待解析的文件");
        let added: Value = ok(
            &engine,
            "note.add",
            json!({ "text": "原笔记", "no_parse": true }),
        );
        let note = &added["note_id"];
        let history: Value = ok(&engine, "note.history", json!({ "note": note }));
        let base = &history["versions"][0]["version_id"];

        let check = |documents, pending| {
            let stats: ProjectStats = ok(&engine, "project.stats", json!({}));
            assert_eq!(stats.documents, documents);
            assert_eq!(stats.attention.parse_failed, 1);
            assert_eq!(
                stats.parse.iter().map(|entry| entry.count).sum::<u64>(),
                documents
            );
            assert_eq!(
                stats
                    .parse
                    .iter()
                    .find(|entry| entry.state == "pending")
                    .unwrap()
                    .count,
                pending,
            );
            let list: DocumentList = ok(&engine, "doc.list", json!({ "status": ["failed"] }));
            assert_eq!(list.page.total, 1);
            assert_eq!(list.documents[0].document_id, failed_file);
            let status: ParseStatus = ok(&engine, "parse.status", json!({ "failed": true }));
            assert_eq!(
                status.tasks.iter().map(|entry| entry.count).sum::<u64>(),
                documents
            );
            assert_eq!(status.failures.len(), 1);
            assert_eq!(status.failures[0].reason, "parse_error");
            assert_eq!(status.failures[0].count, 1);
            let page = status.failed.unwrap();
            assert_eq!(page.page.total, 1);
            assert_eq!(page.items[0].document_id, failed_file);
        };
        check(3, 2);
        let _: Value = ok(
            &engine,
            "doc.delete",
            json!({ "document": deleted_file, "yes": true }),
        );
        check(2, 1);
        let _: Value = ok(
            &engine,
            "note.edit",
            json!({
                "note": note, "base_version": base, "text": "笔记新版", "no_parse": true
            }),
        );
        check(2, 1);
    }

    #[test]
    fn prs_003_log_005_visible_retired_and_older_failed_tasks_are_excluded() {
        let env = Env::new();
        let engine = env.engine();
        let pending = import(&env, &engine, "重解析.txt", "等待新代次解析");
        let first = claim(&engine);
        assert_eq!(first.subject_id, pending);
        settle(&engine, &first, &failed_outcome(Reason::ParseError), None);
        let retired = import(&env, &engine, "已恢复.txt", "可见但还没有新任务的资料");
        let (_runtime, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
        session
            .db
            .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
                assert_eq!(parse::requeue_document(tx, &pending)?, Some(1));
                // 正常恢复会入新队；用夹具保留已退役任务，验证缺少新任务时的读侧口径。
                parse::retire_document(tx, &retired)
            })
            .unwrap();

        let stats: ProjectStats = ok(&engine, "project.stats", json!({}));
        assert_eq!(stats.documents, 2);
        assert_eq!(stats.attention.parse_failed, 0);
        assert!(
            stats
                .parse
                .iter()
                .any(|entry| entry.state == "none" && entry.count == 1)
        );
        let list: DocumentList = ok(&engine, "doc.list", json!({ "status": ["none"] }));
        assert_eq!(list.page.total, 1);
        assert_eq!(list.documents[0].document_id, retired);
        assert!(list.documents[0].parse_status.is_none());
        let all: DocumentList = ok(&engine, "doc.list", json!({}));
        assert_eq!(
            all.documents
                .iter()
                .find(|row| row.document_id == retired)
                .unwrap()
                .parse_status,
            None
        );

        let status: ParseStatus = ok(&engine, "parse.status", json!({ "failed": true }));
        assert_eq!(status.tasks.len(), 1);
        assert_eq!(
            (status.tasks[0].state.as_str(), status.tasks[0].count),
            ("queued", 1)
        );
        assert!(status.failures.is_empty());
        assert_eq!(status.failed.unwrap().page.total, 0);
        let requeued = session
            .db
            .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
                parse::retry_failed(tx, |_| true)
            })
            .unwrap();
        assert_eq!(requeued, 0);
        assert!(
            session
                .db
                .read(jobs::state_counts)
                .unwrap()
                .contains(&(jobs::TaskState::Failed, 1))
        );
    }

    /// 一份文档的首次文件名。
    fn list_name(engine: &Engine, document: &str) -> String {
        let detail: DocumentDetail = ok(engine, "doc.show", json!({ "document": document }));
        detail.document.first_file_name.expect("有文件名")
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use clairmap_contracts::cli::ErrorInfo;
    use clairmap_contracts::ingest::ImportReport;
    use clairmap_contracts::note::NoteAddResult;
    use clairmap_contracts::parse_cmd::{ParseStatus, ParseSummary};
    use clairmap_contracts::worker::AttemptResult;
    use serde::de::DeserializeOwned;

    use super::*;
    use crate::commands::{ParsePrompts, ScriptedPrompts};
    use crate::infra::jobs::{self, TreeBudget};
    use crate::infra::sandbox::AttemptOutcome;
    use crate::modules::audit::{EventSummary, list_events};
    use crate::runtime::test_support::Env;

    /// 假的消费运行的操作 ID。
    const OP_ID: &str = "0190bbbb-0000-7000-8000-0000000000aa";

    /// 导入一个文件（不接着解析；任务随入库入队），返回文档 ID。
    fn import_one(env: &Env, engine: &Engine, name: &str, body: &str) -> String {
        let path = env.root().join("资料").join(name);
        fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
        fs::write(&path, body).expect("写文件");
        let report: Value = ok(
            engine,
            "import",
            json!({ "paths": [text(&path)], "no_parse": true }),
        );
        report["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID")
            .to_string()
    }

    /// 命令的结果：成功为数据；带结果的失败也给出数据与错误；没有数据的失败让测试失败。
    fn reply<T: DeserializeOwned>(
        engine: &Engine,
        name: &str,
        params: Value,
    ) -> (T, Option<ErrorInfo>) {
        let reply = engine
            .run_command(name, params)
            .unwrap_or_else(|error| panic!("{name} 执行失败：{error}"));
        let data = serde_json::from_value(reply.data.clone())
            .unwrap_or_else(|error| panic!("{name} 的输出不合契约：{error}\n{}", reply.data));
        (data, reply.error)
    }

    fn ok<T: DeserializeOwned>(engine: &Engine, name: &str, params: Value) -> T {
        let (data, error) = reply(engine, name, params);
        assert!(error.is_none(), "{name}：{error:?}");
        data
    }

    /// 命令没有数据的失败。
    fn fail(engine: &Engine, name: &str, params: Value) -> CommandError {
        match engine.run_command(name, params) {
            Err(error) => error,
            Ok(reply) => panic!("{name} 应失败：{:?}", reply.data),
        }
    }

    fn text(path: &Path) -> String {
        path.display().to_string()
    }

    /// 一棵资料树：两个文件（一个文件名带终端控制序列与双向控制字符，用来确认提示里没有它）。
    fn corpus(env: &Env) -> PathBuf {
        let root = env.root().join("资料");
        fs::create_dir_all(root.join("报价")).expect("建目录");
        fs::write(root.join("合同.txt"), "合同正文").expect("写文件");
        // Windows 的文件名里不能有 ESC（U+001B）这类控制字符，那里只留双向控制字符
        let hostile = if cfg!(windows) {
            "报价/报价单\u{202e}txtq.txt"
        } else {
            "报价/报价单\u{1b}[31m\u{202e}txtq.txt"
        };
        fs::write(root.join(hostile), "报价单正文").expect("写文件");
        root
    }

    fn import(engine: &Engine, root: &Path, extra: Value) -> (ImportReport, Option<ErrorInfo>) {
        let mut params = json!({ "paths": [text(root)], "recursive": true });
        for (key, value) in extra.as_object().expect("对象") {
            params[key] = value.clone();
        }
        reply(engine, "import", params)
    }

    /// 先把全局状态加载好并取走“新生成主密钥”的一次性提示，之后数到的提示都是命令自己的。
    fn ready(engine: &Engine) {
        let _ = engine.runtime().expect("状态");
        drop(engine.take_notices());
    }

    /// 默认项目的项目库（只读事件用）。
    fn project_db(engine: &Engine) -> crate::infra::db::Db {
        let runtime = engine.runtime().expect("状态");
        project::open_project_db(&runtime.project_env(), &runtime.default_project_id)
            .expect("打开项目库")
    }

    /// 默认项目的写会话（直接写任务表用；用完就丢）。
    fn session(engine: &Engine) -> ProjectSession {
        let runtime = engine.runtime().expect("状态");
        project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
            .expect("会话")
    }

    /// 项目链上 `parse` 的事件：（结果，detail）。
    fn parse_events(engine: &Engine) -> Vec<(String, Value)> {
        list_events(&project_db(engine))
            .expect("事件")
            .into_iter()
            .filter(|event| event.action == "parse")
            .map(|event| {
                (
                    event.outcome.clone(),
                    event.detail.clone().unwrap_or(Value::Null),
                )
            })
            .collect()
    }

    fn global_denied(engine: &Engine, action: &str) -> Vec<EventSummary> {
        let runtime = engine.runtime().expect("状态");
        list_events(&runtime.global)
            .expect("全局链")
            .into_iter()
            .filter(|event| event.action == action && event.outcome == "denied")
            .collect()
    }

    /// 文档的最新一代任务：（状态，代次，尝试次数）。
    fn latest(engine: &Engine, document: &str) -> (String, u32, u32) {
        let task = project_db(engine)
            .read(|view| jobs::latest_task(view, document))
            .expect("读任务")
            .expect("有任务");
        (
            task.state.as_str().to_string(),
            task.generation,
            task.attempts,
        )
    }

    /// 不经消费运行，直接把文档的任务记成失败（`timeout`，尝试 1 次）：`--retry-failed` 与 `doc reparse` 的用例要已结束的任务。
    fn fail_task(engine: &Engine, document: &str) {
        fail_task_with(engine, document, Reason::Timeout);
    }

    /// 同 [`fail_task`]，原因由用例给。
    fn fail_task_with(engine: &Engine, document: &str, reason: Reason) {
        end_task(engine, document, AttemptResult::Failed, Some(reason));
    }

    /// 同 [`fail_task`]，但把文档的任务记成 `blocked`（`password_required`）：结束前的口令提示与 `parse status` 的用例要等口令的任务。
    fn block_task(engine: &Engine, document: &str) {
        end_task(engine, document, AttemptResult::Blocked, None);
    }

    fn end_task(engine: &Engine, document: &str, result: AttemptResult, reason: Option<Reason>) {
        let session = session(engine);
        session
            .db
            .write(
                OpSpec::new(AuditAction::Import, session.via).target(document),
                |tx| -> Result<(), SqlError> {
                    let task = jobs::latest_task(&tx.query_view(), document)
                        .ok()
                        .flatten()
                        .ok_or_else(|| SqlError::row_shape(0))?;
                    let claimed = jobs::claim(tx, &task.task_id, "test-setup")?
                        .ok_or_else(|| SqlError::row_shape(1))?;
                    let outcome = AttemptOutcome::bare(result, reason);
                    jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
                    Ok(())
                },
            )
            .expect("结束任务");
    }

    /// 把文档所在树的还排着的任务暂缓（`held`）。
    fn hold_task(engine: &Engine, document: &str) {
        let session = session(engine);
        let root = session
            .db
            .read(|view| jobs::root_task_of(view, document))
            .expect("读")
            .expect("文档有任务");
        session
            .db
            .write(
                OpSpec::new(AuditAction::Parse, session.via),
                |tx| -> Result<u64, SqlError> { parse::hold_tree(tx, &root) },
            )
            .expect("暂缓");
    }

    /// 一次消费运行的结果数据（只有认领数与 `blocked` 的尝试数有意义）：结束前的口令提示的用例用它当第一次运行的结果。
    fn outcome(taken: u64, blocked: u64) -> ParseOutcome {
        ParseOutcome {
            op_id: OP_ID.to_string(),
            counts: jobs::RunCounts {
                taken,
                blocked,
                ..Default::default()
            },
            sandbox_level: SandboxLevel::L2,
            degraded: false,
            missing: Vec::new(),
            net_basis: None,
            exposed_volumes: Vec::new(),
            exposed_file_systems: Vec::new(),
            unchecked_roots: 0,
            volume_list_truncated: false,
            limit_reached: false,
            held: 0,
            children_published: 0,
            estimate: None,
        }
    }

    /// 只有解析阶段结果的一次消费运行（测试里不跑抽取）。
    fn queued(parse: ParseOutcome) -> QueueOutcome {
        QueueOutcome {
            parse,
            extract: None,
        }
    }

    /// 项目链上 `password_add` 事件的 detail。
    fn password_events(engine: &Engine) -> Vec<Value> {
        list_events(&project_db(engine))
            .expect("事件")
            .into_iter()
            .filter(|event| event.action == "password_add")
            .map(|event| event.detail.unwrap_or(Value::Null))
            .collect()
    }

    /// 一次消费运行的结果数据里，没有 worker 的测试环境的形态：没有开始，计数为 0。
    fn assert_not_started(summary: &ParseSummary, trigger: &str) {
        assert_eq!(summary.trigger, trigger);
        assert!(summary.parse_unavailable, "{summary:?}");
        assert!(!summary.conflict);
        assert_eq!((summary.taken, summary.done, summary.failed), (0, 0, 0));
        assert!(summary.unprotected_locations.is_empty());
    }

    // ---------------------------------------------------------------------------------------------
    // 自动消费（D55 第 1 点；sandbox.md 第 14.3、14.5、14.6 节）
    // ---------------------------------------------------------------------------------------------

    /// `import` 之后接着消费：结果数据带 `parse`；沙箱不可用时只给一条提示，导入照常成功，任务留在 `queued`；
    /// begin 事件的 `trigger` 是 `import`。提示里没有资料的名称。
    #[test]
    fn ing_005_import_parses_afterwards_and_a_sandbox_refusal_is_only_a_notice() {
        let env = Env::new();
        let engine = env.engine();
        ready(&engine);
        let root = corpus(&env);
        let (report, error): (ImportReport, _) = import(&engine, &root, json!({}));
        assert!(error.is_none(), "{error:?}");
        assert_eq!(report.counts.imported, 2);
        let parse = report.parse.as_ref().expect("接着解析：结果里有 parse");
        assert_not_started(parse, "import");
        // 任务留在 queued（没有 worker 可执行文件：没有取任何任务）。
        for item in &report.items {
            if let Some(document) = &item.document_id {
                assert_eq!(latest(&engine, document).0, "queued");
            }
        }
        let notices = engine.take_notices();
        assert_eq!(notices.len(), 1, "一条提示：{notices:?}");
        assert!(
            notices[0].contains("没有接着解析")
                && notices[0].contains("留在解析队列")
                && notices[0].contains("doctor"),
            "{}",
            notices[0]
        );
        assert!(
            !notices[0].contains("合同")
                && !notices[0].contains("报价单")
                && !notices[0].contains('\u{1b}'),
            "提示里没有资料的名称：{}",
            notices[0]
        );
        let events = parse_events(&engine);
        assert_eq!(events.len(), 2, "begin 与 failed 各一条：{events:?}");
        assert_eq!(events[0].0, "success");
        assert_eq!(events[0].1["phase"], "begin");
        assert_eq!(events[0].1["trigger"], "import");
        assert_eq!(events[1].0, "failure");
        assert_eq!(events[1].1["error_class"], "worker_unavailable");
        assert_eq!(events[1].1["op_id"], events[0].1["op_id"]);
        // 没有开始的结果数据没有操作 ID（失败事件里才有；`ParseNotStarted` 不带它）。
        assert!(parse.op_id.is_empty());
        // 下一步建议：修好沙箱。
        let steps = super::super::find("import").expect("已登记").suggestions(
            &json!({ "batch": { "batch_id": report.batch.batch_id }, "parse": parse }),
        );
        assert!(
            steps.iter().any(|step| step.starts_with("clairmap doctor")),
            "{steps:?}"
        );
    }

    /// `--no-parse` 跳过：没有 `parse` 对象、没有提示、没有 `parse` 事件；任务照常入队。
    #[test]
    fn ing_005_no_parse_skips_the_queue_without_notices_or_events() {
        let env = Env::new();
        let engine = env.engine();
        ready(&engine);
        let root = corpus(&env);
        let report: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true }),
        );
        assert!(report.parse.is_none(), "{:?}", report.parse);
        assert!(engine.take_notices().is_empty());
        assert!(parse_events(&engine).is_empty());
        for item in &report.items {
            if let Some(document) = &item.document_id {
                assert_eq!(latest(&engine, document).0, "queued");
            }
        }
    }

    /// 没有新入队任务时也消费队列里已有的：`--on-duplicate remind` 的重复导入（不追加出处、不建任务）与内容重复的随手记
    /// 照样尝试消费；`note add` 的 `trigger` 是 `note`。
    #[test]
    fn ing_005_a_duplicate_import_or_note_still_drains_the_existing_queue() {
        let env = Env::new();
        let engine = env.engine();
        ready(&engine);
        let root = corpus(&env);
        let first: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true }),
        );
        let documents: Vec<String> = first
            .items
            .iter()
            .filter_map(|item| item.document_id.clone())
            .collect();
        // remind：全部重复，没有新任务；仍然接着消费（测试环境里沙箱不可用：结果带标志）。
        let (again, error): (ImportReport, _) =
            import(&engine, &root, json!({ "on_duplicate": "remind" }));
        assert!(error.is_none());
        assert_eq!(again.counts.duplicate, 2);
        assert_not_started(again.parse.as_ref().expect("有 parse"), "import");
        drop(engine.take_notices());
        // 随手记（内容第一次进库）：trigger 是 note；任务留在 queued。
        let note: NoteAddResult = ok(&engine, "note.add", json!({ "text": "一条现场笔记" }));
        assert_not_started(note.parse.as_ref().expect("有 parse"), "note");
        assert_eq!(latest(&engine, &note.document_id).0, "queued");
        let events = parse_events(&engine);
        let triggers: Vec<&str> = events
            .iter()
            .filter(|(_, detail)| detail["phase"] == "begin")
            .map(|(_, detail)| detail["trigger"].as_str().unwrap())
            .collect();
        assert_eq!(triggers, ["import", "note"], "{events:?}");
        assert_eq!(events.len(), 4, "各一对 begin / failed");
        // 重复的随手记（remind，不建新笔记）也照样消费。
        let repeated: NoteAddResult = ok(
            &engine,
            "note.add",
            json!({ "text": "一条现场笔记", "on_duplicate": "remind" }),
        );
        assert!(!repeated.created_note);
        assert_not_started(repeated.parse.as_ref().expect("有 parse"), "note");
        assert_eq!(parse_events(&engine).len(), 6);
        for document in &documents {
            assert_eq!(latest(&engine, document).0, "queued", "都在队列里");
        }

        // 队列空了（任务都已结束）而这次又没有新任务：不探测沙箱、不记事件、没有 `parse` 对象、没有提示。
        for document in &documents {
            fail_task(&engine, document);
        }
        fail_task(&engine, &note.document_id);
        drop(engine.take_notices());
        let settled: NoteAddResult = ok(
            &engine,
            "note.add",
            json!({ "text": "一条现场笔记", "on_duplicate": "remind" }),
        );
        assert!(settled.parse.is_none(), "{:?}", settled.parse);
        assert!(engine.take_notices().is_empty());
        assert_eq!(parse_events(&engine).len(), 6, "没有新的消费运行");
    }

    /// 已有存活的消费运行时，自动消费只给一条提示，结果数据 `conflict` 为真，原命令照常成功。
    #[test]
    fn ing_005_a_live_consumer_makes_auto_parse_a_notice_with_the_conflict_flag() {
        let env = Env::new();
        let engine = env.engine();
        ready(&engine);
        let root = corpus(&env);
        let _: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true }),
        );
        let holder = session(&engine);
        let live = holder
            .db
            .begin_op(
                OpSpec::new(AuditAction::Parse, holder.via)
                    .target(holder.id.clone())
                    .exclusive(),
            )
            .expect("先到的运行");
        let note: NoteAddResult = ok(
            &engine,
            "note.add",
            json!({ "text": "另一个进程在解析时记的" }),
        );
        let parse = note.parse.as_ref().expect("有 parse");
        assert!(parse.conflict, "{parse:?}");
        assert!(!parse.parse_unavailable);
        assert_eq!((parse.taken, parse.trigger.as_str()), (0, "note"));
        let notices = engine.take_notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("已有一个解析运行"), "{}", notices[0]);
        // 流水线在登记长操作之前跳过忙锁，仅留下先到运行的开始事件。
        let events = parse_events(&engine);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].1["phase"], "begin");
        live.finish(AuditDetail::new()).expect("收尾");
        drop(holder);
    }

    /// 不生效的环境变量 `CLAIRMAP_SANDBOX_MIN_LEVEL`：每次消费运行给一条提示，解析照常（规范第 5.5、14.2 节）。
    #[test]
    fn sbx_004_the_min_level_environment_variable_is_reminded_on_every_parse_run() {
        let env = Env::new();
        let engine = env.engine_with_env(&[("CLAIRMAP_SANDBOX_MIN_LEVEL", "L0")]);
        ready(&engine);
        let root = corpus(&env);
        let report: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true }),
        );
        assert!(report.parse.is_some());
        let notices = engine.take_notices();
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(
            notices
                .iter()
                .any(|notice| notice.contains("CLAIRMAP_SANDBOX_MIN_LEVEL")
                    && notice.contains("不生效")),
            "{notices:?}"
        );
        assert!(
            notices.iter().all(|notice| !notice.contains("L0")),
            "不回显变量的值：{notices:?}"
        );
        // 不解析的命令不提示。
        let _: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true }),
        );
        assert!(engine.take_notices().is_empty());
    }

    // ---------------------------------------------------------------------------------------------
    // parse run / doc reparse（D55 第 2、4 点）
    // ---------------------------------------------------------------------------------------------

    /// `parse run`：沙箱不可用时是带结果数据的失败（`SANDBOX_UNAVAILABLE`，`parse_unavailable` 为真），begin 事件的
    /// `trigger` 是 `manual`；`--limit 0` 是用法错误。
    #[test]
    fn prs_003_parse_run_reports_an_unavailable_sandbox_with_data() {
        let env = Env::new();
        let engine = env.engine();
        let root = corpus(&env);
        let first: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true }),
        );
        assert_eq!(
            fail(&engine, "parse.run", json!({ "limit": 0 })).code,
            ErrorCode::Usage
        );
        let (summary, error): (ParseSummary, _) = reply(&engine, "parse.run", json!({}));
        let error = error.expect("沙箱不可用是带结果的失败");
        assert_eq!(error.code, ErrorCode::SandboxUnavailable);
        assert!(
            error.message.contains("没有开始")
                && error
                    .hint
                    .as_deref()
                    .is_some_and(|hint| hint.contains("doctor"))
        );
        assert_not_started(&summary, "manual");
        let events = parse_events(&engine);
        // 容器类格式登记了种类之后，`parse run` 之前多一个 unsupported 自动重排的写事务（D51 第 6 点）：一条 `requeued` 事件。
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].1["requeued"], 0);
        assert_eq!(events[1].1["trigger"], "manual");
        assert_eq!(events[2].1["error_class"], "worker_unavailable");
        let steps = super::super::find("parse.run")
            .expect("已登记")
            .suggestions(&json!(summary));
        assert!(
            steps.iter().any(|step| step.starts_with("clairmap doctor")),
            "{steps:?}"
        );
        for item in &first.items {
            if let Some(document) = &item.document_id {
                assert_eq!(latest(&engine, document).0, "queued", "任务留在队列");
            }
        }
    }

    /// `parse run --retry-failed`：失败的任务改回 `queued`、尝试次数清零，消费运行之前记一条 `parse` 事件（`requeued` 为个数）。
    #[test]
    fn prs_003_retry_failed_requeues_failed_tasks_before_the_run() {
        let env = Env::new();
        let engine = env.engine();
        let root = corpus(&env);
        let first: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true }),
        );
        let documents: Vec<String> = first
            .items
            .iter()
            .filter_map(|item| item.document_id.clone())
            .collect();
        fail_task(&engine, &documents[0]);
        assert_eq!(latest(&engine, &documents[0]), ("failed".into(), 0, 1));
        let (_summary, error): (ParseSummary, _) =
            reply(&engine, "parse.run", json!({ "retry_failed": true }));
        assert_eq!(
            error.expect("沙箱不可用").code,
            ErrorCode::SandboxUnavailable
        );
        assert_eq!(latest(&engine, &documents[0]), ("queued".into(), 0, 0));
        assert_eq!(latest(&engine, &documents[1]).0, "queued");
        let events = parse_events(&engine);
        assert_eq!(events.len(), 3, "{events:?}");
        assert_eq!(events[0].0, "success");
        assert_eq!(events[0].1["requeued"], 1);
        assert!(events[0].1.get("phase").is_none(), "单事务事件，不是长操作");
        assert_eq!(events[1].1["phase"], "begin");
        assert_eq!(events[2].1["phase"], "failed");
        // 没有 --retry-failed 时仍有 unsupported 的自动重排（容器类格式已登记种类）：一条 `requeued` 事件加运行的起止。
        drop(engine.take_notices());
        let _: ParseSummary = ok_none(&engine, "parse.run", json!({}));
        let events = parse_events(&engine);
        assert_eq!(events.len(), 6, "{events:?}");
        assert!(
            events[3].1.get("requeued").is_some() && events[3].1.get("phase").is_none(),
            "{events:?}"
        );
    }

    /// `ok` 的镜像：允许带结果的失败，返回数据。
    fn ok_none<T: DeserializeOwned>(engine: &Engine, name: &str, params: Value) -> T {
        reply(engine, name, params).0
    }

    /// `doc reparse`：还没认领的任务沿用原代次再消费；最新一代已结束时代次加一入队再消费（`trigger` 是 `reparse`）；
    /// 已在运行时什么也不改（`CONFLICT`，`conflict` 为真），给出可以原样重来的命令；找不到文档是 `NOT_FOUND`。
    #[test]
    fn prs_008_doc_reparse_reuses_a_queued_task_or_enqueues_a_new_generation() {
        let env = Env::new();
        let engine = env.engine();
        let root = corpus(&env);
        let first: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true }),
        );
        let documents: Vec<String> = first
            .items
            .iter()
            .filter_map(|item| item.document_id.clone())
            .collect();
        assert_eq!(
            fail(
                &engine,
                "doc.reparse",
                json!({ "document": "doc_0000000000" })
            )
            .code,
            ErrorCode::NotFound
        );
        // 仍在排队：沿用原代次并去消费（这里沙箱不可用），不新建一代。
        let (summary, error): (ParseSummary, _) =
            reply(&engine, "doc.reparse", json!({ "document": documents[0] }));
        assert_eq!(
            error.expect("沙箱不可用").code,
            ErrorCode::SandboxUnavailable
        );
        assert_not_started(&summary, "reparse");
        assert_eq!(latest(&engine, &documents[0]), ("queued".into(), 0, 0));
        let events = parse_events(&engine);
        assert_eq!(events.len(), 3, "{events:?}");
        assert_eq!(events[0].0, "success");
        assert_eq!(events[0].1, json!({ "requeued": 0, "reused": true }));
        assert_eq!(events[1].1["trigger"], "reparse");

        // 最新一代已结束：代次加一入队（一条 requeued 的单事务事件），再消费。
        fail_task(&engine, &documents[1]);
        let (summary, error): (ParseSummary, _) = reply(
            &engine,
            "doc.reparse",
            json!({ "document": &documents[1][..20] }),
        );
        assert_eq!(
            error.expect("沙箱不可用").code,
            ErrorCode::SandboxUnavailable
        );
        assert_not_started(&summary, "reparse");
        assert_eq!(latest(&engine, &documents[1]), ("queued".into(), 1, 0));
        let events = parse_events(&engine);
        assert_eq!(events.len(), 6, "{events:?}");
        assert_eq!(events[3].1, json!({ "requeued": 1 }));
        assert_eq!(events[3].0, "success");
        assert_eq!(events[4].1["trigger"], "reparse");
        // 新一代在排队：再 reparse 不新建。
        let (_again, error): (ParseSummary, _) =
            reply(&engine, "doc.reparse", json!({ "document": &documents[1] }));
        assert_eq!(
            error.expect("沙箱不可用").code,
            ErrorCode::SandboxUnavailable
        );
        assert_eq!(latest(&engine, &documents[1]), ("queued".into(), 1, 0));
        assert_eq!(parse_events(&engine).len(), 9);
    }

    /// `doc reparse` 遇到已在运行的任务：不改选择、不新建一代，留一条 `op_conflict`，给出带原参数的完整命令。
    #[test]
    fn prs_008_doc_reparse_reports_a_running_task_with_the_full_retry_command() {
        let env = Env::new();
        let engine = env.engine();
        let root = corpus(&env);
        let first: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true }),
        );
        let document = first
            .items
            .iter()
            .filter(|item| item.path.ends_with(".txt"))
            .find_map(|item| item.document_id.clone())
            .expect("有 .txt 资料");
        let session = session(&engine);
        session
            .db
            .write(
                OpSpec::new(AuditAction::Import, session.via),
                |tx| -> Result<(), SqlError> {
                    let task = jobs::latest_task(&tx.query_view(), &document)?
                        .ok_or_else(|| SqlError::row_shape(0))?;
                    jobs::claim(tx, &task.task_id, "test-running")?
                        .ok_or_else(|| SqlError::row_shape(1))?;
                    Ok(())
                },
            )
            .expect("认领");
        for (params, tail) in [
            (json!({ "document": document }), String::new()),
            (
                json!({ "document": document, "read_as": "table", "until": "parse" }),
                " --until parse".to_string(),
            ),
        ] {
            let (summary, error): (ParseSummary, _) = reply(&engine, "doc.reparse", params);
            let error = error.expect("带结果的失败");
            assert_eq!(error.code, ErrorCode::Conflict);
            let read_as = if tail.is_empty() {
                ""
            } else {
                " --read-as table"
            };
            assert_eq!(error.message.contains("选择没有记下"), !tail.is_empty());
            let command = format!(
                "clairmap doc reparse {document}{read_as} --project {}{tail}",
                session.id
            );
            assert!(error.hint.expect("提示").ends_with(&command));
            assert!(summary.conflict && !summary.parse_unavailable);
            assert_eq!(summary.trigger, "reparse");
        }
        assert_eq!(latest(&engine, &document), ("running".into(), 0, 0));
        let events = parse_events(&engine);
        assert_eq!(events.len(), 2, "没有消费运行：{events:?}");
        for event in &events {
            assert_eq!(event.0, "failure");
            assert_eq!(event.1["error_class"], "op_conflict");
        }
    }

    /// `parse status`：各状态的任务数、`--failed` 的清单（失败文档的 ID、状态、原因、代次、尝试次数）、`running` 由存活的
    /// 消费运行决定；条数越界是 `USAGE`。
    #[test]
    fn prs_003_parse_status_counts_states_and_lists_failed_documents() {
        let env = Env::new();
        let engine = env.engine();
        let root = corpus(&env);
        let first: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true }),
        );
        let documents: Vec<String> = first
            .items
            .iter()
            .filter_map(|item| item.document_id.clone())
            .collect();
        fail_task(&engine, &documents[0]);
        let status: ParseStatus = ok(&engine, "parse.status", json!({}));
        assert_eq!(
            status
                .tasks
                .iter()
                .map(|t| (t.state.as_str(), t.count))
                .collect::<Vec<_>>(),
            [("queued", 1), ("failed", 1)]
        );
        assert!(!status.running);
        assert!(status.failed.is_none());
        assert_eq!(
            status
                .failures
                .iter()
                .map(|f| (f.reason.as_str(), f.count))
                .collect::<Vec<_>>(),
            [("timeout", 1)]
        );
        let failed: ParseStatus = ok(
            &engine,
            "parse.status",
            json!({ "failed": true, "limit": 1 }),
        );
        let page = failed.failed.as_ref().expect("清单");
        assert_eq!(
            page.page,
            clairmap_contracts::ingest::PageInfo {
                offset: 0,
                limit: 1,
                total: 1
            }
        );
        assert_eq!(page.items[0].document_id, documents[0]);
        assert_eq!(page.items[0].state, "failed");
        assert_eq!(page.items[0].reason.as_deref(), Some("timeout"));
        assert_eq!((page.items[0].generation, page.items[0].attempts), (0, 1));
        assert!(page.items[0].detected_family.is_none());
        assert_eq!(
            fail(
                &engine,
                "parse.status",
                json!({ "failed": true, "limit": 0 })
            )
            .code,
            ErrorCode::Usage
        );
        assert_eq!(
            fail(
                &engine,
                "parse.status",
                json!({ "failed": true, "limit": 10_001 })
            )
            .code,
            ErrorCode::Usage
        );
        // 归档项目可读。
        let holder = session(&engine);
        let live = holder
            .db
            .begin_op(
                OpSpec::new(AuditAction::Parse, holder.via)
                    .target(holder.id.clone())
                    .exclusive(),
            )
            .expect("运行");
        let running: ParseStatus = ok(&engine, "parse.status", json!({}));
        assert!(running.running);
        live.finish(AuditDetail::new()).expect("收尾");
    }

    /// 归档项目：`parse run`、`doc reparse` 被拒绝（`DENIED`，全局链记 `denied`）；`import` 与 `note add` 同样；
    /// 登记之后复核才发现归档（`ParseError::Archived`）时命令层也在全局链记 `denied`。
    #[test]
    fn prj_006_archived_projects_refuse_parsing_and_the_denial_is_recorded() {
        let env = Env::new();
        let engine = env.engine();
        let project: clairmap_contracts::project::ProjectDetail = ok(
            &engine,
            "project.create",
            json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技" }),
        );
        let root = corpus(&env);
        let first: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true, "project": project.id }),
        );
        let document = first.items[0].document_id.clone().expect("有文档");
        let _: Value = ok(&engine, "project.archive", json!({ "project": project.id }));
        for (name, params) in [
            ("parse.run", json!({ "project": project.id })),
            (
                "doc.reparse",
                json!({ "document": document, "project": project.id }),
            ),
            (
                "note.add",
                json!({ "text": "归档后", "project": project.id }),
            ),
        ] {
            assert_eq!(
                fail(&engine, name, params).code,
                ErrorCode::Denied,
                "{name}"
            );
        }
        assert_eq!(
            fail(
                &engine,
                "import",
                json!({ "paths": [text(&root)], "recursive": true, "project": project.id })
            )
            .code,
            ErrorCode::Denied
        );
        assert_eq!(
            global_denied(&engine, "parse").len(),
            2,
            "parse run 与 doc reparse 各一条"
        );
        assert_eq!(global_denied(&engine, "note_add").len(), 1);
        assert_eq!(global_denied(&engine, "import").len(), 1);
        assert!(
            global_denied(&engine, "parse").iter().all(|event| event
                .detail
                .as_ref()
                .is_some_and(|detail| detail["error_class"] == "project_archived")),
            "{:?}",
            global_denied(&engine, "parse")
        );

        // 登记之后复核才发现（消费运行返回 Archived）：命令层记 denied 并以 DENIED 报错。
        let runtime = engine.runtime().expect("状态");
        let second: clairmap_contracts::project::ProjectDetail = ok(
            &engine,
            "project.create",
            json!({ "company_name": "乙示例科技有限公司", "short_name": "乙" }),
        );
        let session =
            project::open_session_for_write(&runtime.project_env(), &second.id).expect("会话");
        let error = archived_denied(&runtime, &session);
        assert_eq!(error.code, ErrorCode::Denied);
        assert!(
            error
                .hint
                .as_deref()
                .is_some_and(|hint| hint.contains("unarchive"))
        );
        assert_eq!(global_denied(&engine, "parse").len(), 3);
    }

    // ---------------------------------------------------------------------------------------------
    // 一次性提示与下一步建议（LOG-004、PLT-018）
    // ---------------------------------------------------------------------------------------------

    /// 一次消费运行之后的提示：降级一条（带等级、缺失项代号、指向 doctor）、挡不住的每个卷一条、有卷未能检查一条、
    /// 要检查的卷超过上限一条；不降级且没有卷时没有提示。只有计数、枚举与产品自己的卷路径。
    #[test]
    fn sbx_004_a_degraded_run_explains_the_level_and_missing_items_once_per_run() {
        let outcome = ParseOutcome {
            op_id: "op".into(),
            counts: Default::default(),
            sandbox_level: SandboxLevel::L1,
            degraded: true,
            missing: vec![Missing::FLockOnly, Missing::Cgroup],
            net_basis: Some(clairmap_contracts::worker::NetBasis::Seccomp),
            exposed_volumes: vec!["E:\\".into(), "/mnt/usb".into()],
            exposed_file_systems: vec![Some("FAT32".into()), None],
            unchecked_roots: 2,
            volume_list_truncated: true,
            limit_reached: false,
            held: 0,
            children_published: 0,
            estimate: None,
        };
        let env = Env::new();
        let engine = env.engine();
        push_run_notices(&engine, &outcome);
        let notices = engine.take_notices();
        assert_eq!(notices.len(), 5, "{notices:#?}");
        assert!(
            notices[0].starts_with("提示：本次解析的沙箱等级为 L1，低于本平台能达到的最高等级"),
            "{}",
            notices[0]
        );
        assert!(
            notices[0].contains("f_lock_only、cgroup") && notices[0].contains("doctor"),
            "{}",
            notices[0]
        );
        assert!(
            notices[0].contains("低于 L2"),
            "L1 另说明隔离不完整：{}",
            notices[0]
        );
        assert!(
            notices[1].contains("E:（FAT32）") && notices[1].contains("建议解析前先弹出"),
            "{}",
            notices[1]
        );
        assert!(
            notices[2].contains("/mnt/usb（文件系统未知）"),
            "{}",
            notices[2]
        );
        assert!(notices[3].contains("有 2 个卷未能检查"), "{}", notices[3]);
        assert!(notices[4].contains("超过 256 个"), "{}", notices[4]);
        // L2 在 Linux 上不降级；Windows 的 L2 降级但不提 L2。
        let mut fine = outcome.clone();
        fine.degraded = false;
        fine.exposed_volumes.clear();
        fine.exposed_file_systems.clear();
        fine.unchecked_roots = 0;
        fine.volume_list_truncated = false;
        push_run_notices(&engine, &fine);
        assert!(engine.take_notices().is_empty());
        let notice = degraded_notice(SandboxLevel::L3, &[]);
        assert!(notice.contains("缺失项：无"), "{notice}");
    }

    /// 自动消费没有完成时的那一条提示：沙箱拒绝（哪一种情形）、产品位置在挡不住的卷上（哪处位置、怎么挪，不含资料路径）、
    /// 已有存活的运行、中途停止、数据库忙、项目状态变化；归档不提示。
    #[test]
    fn log_004_auto_parse_failure_notices_are_fixed_text_without_material() {
        let notice = |error: &ParseError| auto_failure_notice(error);
        let unprotected = ParseError::Unavailable {
            abort: RunAbort {
                reason: Reason::LocationUnprotected,
                cause: AbortCause::LocationUnprotected,
                expected: None,
                unprotected: vec![crate::infra::sandbox::UnprotectedLocation {
                    location: ProductLocation::Key,
                    path: PathBuf::from("/keys"),
                    volume_root: PathBuf::from("E:\\"),
                    file_system: Some("FAT32".into()),
                }],
            },
        };
        let text = notice(&unprotected).expect("有提示");
        assert!(
            text.contains("留在解析队列")
                && text.contains("E:（FAT32）")
                && text.contains("密钥目录"),
            "{text}"
        );
        assert!(
            text.contains("--key-dir") && text.contains("parse run"),
            "{text}"
        );
        let refused = ParseError::Unavailable {
            abort: RunAbort {
                reason: Reason::SandboxUnavailable,
                cause: AbortCause::BelowMinimum,
                expected: None,
                unprotected: Vec::new(),
            },
        };
        let text = notice(&refused).expect("有提示");
        assert!(
            text.contains("预计的沙箱等级低于配置的最低等级（sandbox_unavailable）"),
            "{text}"
        );
        assert!(
            text.contains("doctor") && text.contains("不影响刚才保存的内容"),
            "{text}"
        );
        assert!(
            notice(&ParseError::Conflict)
                .unwrap()
                .contains("已有一个解析运行")
        );
        let stopped = ParseError::Stopped {
            reason: Reason::WorkerUnavailable,
            partial: Box::new(ParseOutcome {
                op_id: String::new(),
                counts: Default::default(),
                sandbox_level: SandboxLevel::L2,
                degraded: false,
                missing: Vec::new(),
                net_basis: None,
                exposed_volumes: Vec::new(),
                exposed_file_systems: Vec::new(),
                unchecked_roots: 0,
                volume_list_truncated: false,
                limit_reached: false,
                held: 0,
                children_published: 0,
                estimate: None,
            }),
        };
        let text = notice(&stopped).expect("有提示");
        assert!(
            text.contains("解析中途")
                && text.contains("worker_unavailable")
                && text.contains("留在队列"),
            "{text}"
        );
        assert!(
            notice(&ParseError::Busy)
                .unwrap()
                .contains("项目库长时间被占用")
        );
        assert!(
            notice(&ParseError::StateChanged {
                error_class: "state_changed"
            })
            .is_some()
        );
        assert!(notice(&ParseError::Archived).is_none(), "归档由错误说明");
    }

    /// 下一步建议（PLT-018）：有失败时建议 `parse status --failed`，因 `--limit` 停下时建议再运行，没有开始时建议 `doctor`，
    /// 已有运行时建议看队列；全都以 `clairmap ` 开头，不插值名称。
    #[test]
    fn plt_018_parse_results_suggest_the_next_command_from_counts_only() {
        let steps = |extra: Value| {
            let mut data =
                json!({ "taken": 3, "done": 2, "failed": 0, "blocked": 0, "unsupported": 1 });
            for (key, value) in extra.as_object().expect("对象") {
                data[key] = value.clone();
            }
            parse_steps_of(&data)
        };
        assert!(
            steps(json!({})).is_empty(),
            "全部处理完、没有失败：没有建议"
        );
        let failed = steps(json!({ "failed": 2 }));
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert!(
            failed[0].starts_with("clairmap parse status --failed  #")
                && failed[0].contains("retry-failed")
        );
        let limit = steps(json!({ "limit_reached": true }));
        assert_eq!(
            limit,
            ["clairmap parse run  # 队列里还有任务，再运行一次继续"]
        );
        let unavailable =
            steps(json!({ "parse_unavailable": true, "unprotected_locations": ["key"] }));
        assert_eq!(unavailable.len(), 1);
        assert!(unavailable[0].starts_with("clairmap doctor  #"));
        let conflict = steps(json!({ "conflict": true }));
        assert!(conflict[0].starts_with("clairmap parse status  #"));
        // 等待口令 → password add（非交互时没有提示输入口令，D63 第 5 点）；已暂缓 → resume-held（D68 第 5 点）。
        assert_eq!(
            steps(json!({ "blocked": 1 })),
            ["clairmap password add  # 1 个加密文件等待口令；补上后自动重新入队解析"]
        );
        assert_eq!(
            steps(json!({ "held": 2, "limit_reached": true })),
            [
                "clairmap parse run --resume-held  # 2 个任务已暂缓（长树的预计耗时超过阈值），放回队列接着处理",
                "clairmap parse run  # 队列里还有任务，再运行一次继续"
            ]
        );
        assert!(steps(json!({ "blocked": 0, "held": 0 })).is_empty());
        // parse status：三个计数各自给建议；带了 --failed 的清单时不再建议 --failed。
        let status = status_next_steps;
        assert!(
            status(
                &json!({ "awaiting_credentials": 0, "over_limit": 0, "held": 0, "failed": null })
            )
            .is_empty()
        );
        assert_eq!(
            status(
                &json!({ "awaiting_credentials": 3, "over_limit": 1, "held": 2, "failed": null })
            ),
            [
                "clairmap password add  # 3 个加密文件等待口令；补上后自动重新入队解析",
                "clairmap parse run --resume-held  # 2 个任务已暂缓（长树的预计耗时超过阈值），放回队列接着处理",
                "clairmap parse status --failed  # 查看超出展开安全上限的文档（拆开或减小后再导入）"
            ]
        );
        let listed = status(
            &json!({ "awaiting_credentials": 0, "over_limit": 1, "held": 0, "failed": { "items": [] } }),
        );
        assert!(listed.is_empty(), "{listed:?}");
        assert_eq!(
            steps(json!({ "failed": 1, "limit_reached": true })).len(),
            2
        );
        // `import` / `note add` 的结果：只有 `parse` 对象里有可建议的才给。
        assert!(parse_steps_in(&json!({ "counts": { "failed": 1 } })).is_empty());
        assert_eq!(
            parse_steps_in(&json!({ "parse": { "failed": 1 } })).len(),
            1
        );
        assert!(parse_steps_in(&json!({ "parse": { "done": 3 } })).is_empty());
        for spec in [
            super::super::find("parse.run"),
            super::super::find("doc.reparse"),
        ]
        .into_iter()
        .flatten()
        {
            assert!(spec.next_steps.is_some(), "{}", spec.name);
        }
    }

    /// 错误映射：沙箱拒绝 `SANDBOX_UNAVAILABLE`（产品位置在挡不住的卷上时说明位置与挪法），冲突 `CONFLICT`，数据库忙
    /// `CONFLICT`，审计失败与读写错误 `INTERNAL`，完整性 `INTEGRITY`，归档 `DENIED`；文字里没有路径以外的资料内容。
    #[test]
    fn prs_003_parse_failures_map_to_error_codes() {
        let unprotected = ParseError::Unavailable {
            abort: RunAbort {
                reason: Reason::LocationUnprotected,
                cause: AbortCause::LocationUnprotected,
                expected: None,
                unprotected: vec![crate::infra::sandbox::UnprotectedLocation {
                    location: ProductLocation::Data,
                    path: PathBuf::from("/data"),
                    volume_root: PathBuf::from("F:\\"),
                    file_system: None,
                }],
            },
        };
        let error = parse_failure(unprotected);
        assert_eq!(error.code, ErrorCode::SandboxUnavailable);
        assert!(
            error.message.contains("数据目录 /data") && error.message.contains("--data-dir"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("F:（文件系统未知）"),
            "{}",
            error.message
        );
        assert_eq!(
            parse_failure(ParseError::Conflict).code,
            ErrorCode::Conflict
        );
        assert_eq!(parse_failure(ParseError::Busy).code, ErrorCode::Conflict);
        assert_eq!(
            parse_failure(ParseError::Stopped {
                reason: Reason::SandboxUnavailable,
                partial: Box::new(ParseOutcome {
                    op_id: String::new(),
                    counts: Default::default(),
                    sandbox_level: SandboxLevel::L0,
                    degraded: false,
                    missing: Vec::new(),
                    net_basis: None,
                    exposed_volumes: Vec::new(),
                    exposed_file_systems: Vec::new(),
                    unchecked_roots: 0,
                    volume_list_truncated: false,
                    limit_reached: false,
                    held: 0,
                    children_published: 0,
                    estimate: None,
                })
            })
            .code,
            ErrorCode::SandboxUnavailable
        );
        assert_eq!(
            parse_failure(ParseError::Db(DbError::Audit(
                crate::infra::db::AuditError::Encode("test",)
            )))
            .code,
            ErrorCode::Internal
        );
        assert_eq!(parse_failure(ParseError::Archived).code, ErrorCode::Denied);
        assert_eq!(
            parse_failure(ParseError::StateChanged {
                error_class: "project_gone"
            })
            .code,
            ErrorCode::Conflict
        );
    }
    // ---------------------------------------------------------------------------------------------
    // 结束前的口令提示（ADR-0036 D63 第 5 点）
    // ---------------------------------------------------------------------------------------------

    // REQ: ING-009（结束前的口令提示：本次有任务进 blocked 时问一次；给了口令就等同 password add——加入口令本、blocked 以新代次
    //       重排、审计记 password_add——并接着消费（触发方式 password），直到回车跳过或不再有新的 blocked；几次运行的计数累加，
    //       blocked 取最后一次的；非交互时不问、不再消费）
    // REQ: LOG-004（password_add 事件的细节里只有序号与个数，没有口令）
    #[test]
    fn ing_009_end_of_run_password_prompt_adds_the_password_and_consumes_again() {
        let env = Env::new();
        let scripted = Arc::new(ScriptedPrompts::new(&[], &[Some("季度归档"), None]));
        let engine = env
            .engine()
            .with_parse_prompts(scripted.clone() as Arc<dyn ParsePrompts>);
        let a = import_one(&env, &engine, "a.zip", "a");
        let b = import_one(&env, &engine, "b.7z", "b");
        block_task(&engine, &a);
        block_task(&engine, &b);
        assert_eq!(latest(&engine, &a).0, "blocked");
        let project_session = session(&engine);
        // 假的接着消费：记下触发方式与当时任务的状态（口令加入后已以新代次入队）。
        let seen = std::sync::Mutex::new(Vec::new());
        let mut resume = |trigger: Trigger| -> Result<QueueOutcome, ParseError> {
            seen.lock()
                .unwrap()
                .push((trigger, latest(&engine, &a), latest(&engine, &b)));
            // 第一次：a 解析完了，b 口令不对、仍等口令。
            Ok(queued(outcome(2, 1)))
        };
        let (summary, notices) = finish_with_password(
            &engine,
            &project_session,
            Trigger::Manual,
            queued(outcome(2, 2)),
            &mut resume,
        );
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(scripted.asked(), [2, 1], "两次都在等口令的文件数");
        assert_eq!(
            *seen.lock().unwrap(),
            [(
                Trigger::Password,
                ("queued".to_string(), 1, 0),
                ("queued".to_string(), 1, 0)
            )],
            "接着消费一次：两个任务都已以第 1 代入队"
        );
        // 口令本里有这一条；事件只有序号与个数。
        let list: clairmap_contracts::password_cmd::PasswordList =
            ok(&engine, "password.list", json!({}));
        assert_eq!(list.entries.len(), 1);
        assert_eq!(list.entries[0].value, "季度归档");
        let events = password_events(&engine);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(
            (
                events[0]["index"].as_u64(),
                events[0]["added"].as_bool(),
                events[0]["requeued"].as_u64()
            ),
            (Some(1), Some(true), Some(2))
        );
        assert!(!events[0].to_string().contains("季度归档"));
        // 结果数据：两次运行的计数累加，blocked 取最后一次的。
        assert_eq!(summary.trigger, "manual");
        assert_eq!(summary.op_id, OP_ID);
        assert_eq!((summary.taken, summary.blocked), (4, 1));

        // 非交互：不问，不再消费。
        let engine = env.engine();
        let project_session = session(&engine);
        let mut resume = |_trigger: Trigger| -> Result<QueueOutcome, ParseError> {
            panic!("非交互时不接着消费")
        };
        let (summary, notices) = finish_with_password(
            &engine,
            &project_session,
            Trigger::Note,
            queued(outcome(3, 2)),
            &mut resume,
        );
        assert!(notices.is_empty());
        assert_eq!(
            (summary.trigger.as_str(), summary.taken, summary.blocked),
            ("note", 3, 2)
        );
    }

    // REQ: ING-009（口令提示的中止：口令本里已有的口令不重新解析；接着的消费没有完成只给提示，原命令照常成功；口令本已满只提示）
    #[test]
    fn ing_009_password_prompt_stops_when_the_password_is_known_or_the_run_fails() {
        let env = Env::new();
        let scripted = Arc::new(ScriptedPrompts::new(
            &[],
            &[Some("归档"), Some("另一个"), Some("第三个")],
        ));
        let engine = env
            .engine()
            .with_parse_prompts(scripted.clone() as Arc<dyn ParsePrompts>);
        let a = import_one(&env, &engine, "a.zip", "a");
        block_task(&engine, &a);
        // 口令本里已经有这个口令：那些任务都拿它试过，不重新入队、不接着消费。
        let project_session = session(&engine);
        let add = zeroize::Zeroizing::new("归档".to_string());
        let known = super::super::password::add_to_book(&project_session, &add);
        // 空口令本里加入是“新加入”并把 blocked 的任务重排；为造“已在口令本”的局面，先把任务再记成 blocked。
        assert!(known.expect("加入").added);
        drop(add);
        block_task(&engine, &a);
        let mut resume = |_trigger: Trigger| -> Result<QueueOutcome, ParseError> {
            panic!("已在口令本的口令不接着消费")
        };
        let (_summary, notices) = finish_with_password(
            &engine,
            &project_session,
            Trigger::Import,
            queued(outcome(1, 1)),
            &mut resume,
        );
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("已经有这个口令"), "{notices:?}");
        assert_eq!(latest(&engine, &a).0, "blocked");

        // 接着的消费没有完成（已有解析运行在进行）：口令已加入、任务已以新代次入队，只给提示、不再问
        // （同 `password add` 之后自动消费失败时的策略：之后运行 clairmap parse run 即可）。
        let mut calls = 0;
        let mut resume = |_trigger: Trigger| -> Result<QueueOutcome, ParseError> {
            calls += 1;
            Err(ParseError::Conflict)
        };
        let (summary, notices) = finish_with_password(
            &engine,
            &project_session,
            Trigger::Import,
            queued(outcome(1, 1)),
            &mut resume,
        );
        assert_eq!(calls, 1, "消费失败后不再问");
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("解析运行在进行"), "{notices:?}");
        assert_eq!((summary.trigger.as_str(), summary.taken), ("import", 1));
        assert_eq!(
            scripted.asked(),
            [1, 1],
            "共问两次：一次已在口令本，一次给了口令"
        );
        let list: clairmap_contracts::password_cmd::PasswordList =
            ok(&engine, "password.list", json!({}));
        assert_eq!(list.entries.len(), 2, "“归档”与“另一个”；“第三个”没有被问");
        // 排着队等待消费：以 resume 触发再运行时照常处理。
        assert_eq!(latest(&engine, &a).0, "queued");
    }

    // ---------------------------------------------------------------------------------------------
    // parse run --resume-held、parse status 的三个计数（ADR-0036 D62 第 3 点、D68 第 4、5 点）
    // ---------------------------------------------------------------------------------------------

    // REQ: ING-009（parse run --resume-held [<文档>]：消费运行之前的一个写事务把暂缓的任务放回队列——全部，或那棵树的——
    //       并记一条 parse 事件（requeued）；begin 事件的 trigger 是 resume；文档写法同 doc show）
    #[test]
    fn prs_003_resume_held_puts_held_tasks_back_before_the_run() {
        let env = Env::new();
        let engine = env.engine();
        let root = corpus(&env);
        let first: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&root)], "recursive": true, "no_parse": true }),
        );
        let documents: Vec<String> = first
            .items
            .iter()
            .filter_map(|item| item.document_id.clone())
            .collect();
        assert_eq!(documents.len(), 2);
        for document in &documents {
            hold_task(&engine, document);
        }
        assert_eq!(latest(&engine, &documents[0]).0, "held");
        // 导入本身也记 parse 事件（每份文档一条）：下面只看这次运行起的。
        let base = parse_events(&engine).len();
        // 按树：只放回那一棵。
        let (summary, error): (ParseSummary, _) = reply(
            &engine,
            "parse.run",
            json!({ "resume_held": true, "document": &documents[0] }),
        );
        assert_eq!(
            error.expect("沙箱不可用").code,
            ErrorCode::SandboxUnavailable
        );
        assert_eq!(summary.trigger, "resume");
        assert_eq!(latest(&engine, &documents[0]), ("queued".into(), 0, 0));
        assert_eq!(latest(&engine, &documents[1]).0, "held");
        let events = parse_events(&engine);
        let events = &events[base..];
        assert_eq!(events.len(), 3, "{events:?}");
        assert_eq!(events[0].1["requeued"], 1, "{events:?}");
        assert!(events[0].1.get("phase").is_none(), "单事务事件");
        assert_eq!(events[1].1["trigger"], "resume");
        assert_eq!(events[2].1["error_class"], "worker_unavailable");
        // 全部。
        drop(engine.take_notices());
        let (summary, error): (ParseSummary, _) =
            reply(&engine, "parse.run", json!({ "resume_held": true }));
        assert_eq!(
            error.expect("沙箱不可用").code,
            ErrorCode::SandboxUnavailable
        );
        assert_eq!(summary.trigger, "resume");
        assert_eq!(latest(&engine, &documents[1]).0, "queued");
        let events = parse_events(&engine);
        let events = &events[base..];
        assert_eq!(events.len(), 6, "{events:?}");
        assert_eq!(events[3].1["requeued"], 1, "{events:?}");
        assert_eq!(events[4].1["trigger"], "resume");
        // 没有暂缓的任务时照常消费，放回 0 个。
        drop(engine.take_notices());
        let (_summary, error): (ParseSummary, _) =
            reply(&engine, "parse.run", json!({ "resume_held": true }));
        assert_eq!(
            error.expect("沙箱不可用").code,
            ErrorCode::SandboxUnavailable
        );
        let events = parse_events(&engine);
        assert_eq!(events[base + 6].1["requeued"], 0, "{events:?}");
        // 文档不存在：NOT_FOUND；没加 --resume-held 却给了文档：USAGE。
        assert_eq!(
            fail(
                &engine,
                "parse.run",
                json!({ "resume_held": true, "document": "doc_00000000000000000000000000000000" })
            )
            .code,
            ErrorCode::NotFound
        );
        assert_eq!(
            fail(&engine, "parse.run", json!({ "document": &documents[0] })).code,
            ErrorCode::Usage
        );
    }

    // REQ: ING-009（parse status 按等待口令、超出安全上限、已暂缓分开计数；--failed 把三类与失败分开列出）
    #[test]
    fn prs_003_parse_status_counts_waiting_over_limit_and_held_separately() {
        let env = Env::new();
        let engine = env.engine();
        let a = import_one(&env, &engine, "a.zip", "a");
        let b = import_one(&env, &engine, "b.zip", "b");
        let c = import_one(&env, &engine, "c.zip", "c");
        block_task(&engine, &a);
        fail_task_with(&engine, &b, Reason::ArchiveLimit);
        hold_task(&engine, &c);
        let status: ParseStatus = ok(&engine, "parse.status", json!({}));
        assert_eq!(
            (status.awaiting_credentials, status.over_limit, status.held),
            (1, 1, 1)
        );
        let failed: ParseStatus = ok(&engine, "parse.status", json!({ "failed": true }));
        let page = failed.failed.expect("清单");
        assert_eq!(page.page.total, 3);
        let listed: Vec<(String, &str, Option<&str>)> = page
            .items
            .iter()
            .map(|item| {
                (
                    item.document_id.clone(),
                    item.state.as_str(),
                    item.reason.as_deref(),
                )
            })
            .collect();
        assert!(listed.contains(&(a.clone(), "blocked", None)), "{listed:?}");
        assert!(
            listed.contains(&(b.clone(), "failed", Some("archive_limit"))),
            "{listed:?}"
        );
        assert!(listed.contains(&(c.clone(), "held", None)), "{listed:?}");
        // 下一步建议：等待口令 → password add；已暂缓 → resume-held；带了 --failed 的清单时不再建议 --failed。
        let spec = super::super::find("parse.status").expect("已登记");
        let steps = spec.suggestions(&json!(status));
        assert_eq!(
            steps,
            [
                "clairmap password add  # 1 个加密文件等待口令；补上后自动重新入队解析",
                "clairmap parse run --resume-held  # 1 个任务已暂缓（长树的预计耗时超过阈值），放回队列接着处理",
                "clairmap parse status --failed  # 查看超出展开安全上限的文档（拆开或减小后再导入）"
            ]
        );
        let steps = spec.suggestions(&json!({ "awaiting_credentials": 1, "over_limit": 1, "held": 1, "failed": { "items": [] } }));
        assert_eq!(steps.len(), 2, "{steps:?}");
        // 没有等待口令、没有暂缓、没有超限：没有建议。
        let env = Env::new();
        let engine = env.engine();
        let status: ParseStatus = ok(&engine, "parse.status", json!({}));
        assert!(spec.suggestions(&json!(status)).is_empty());
    }

    /// 一段够特别的“识别出的文字”：出现在审计细节、结果数据或提示里都能认出来。
    const OCR_TEXT: &str = "缓存里的识别文字 TEST-OCR-7f3a";

    /// 给文档写一项 OCR 缓存（图片键由 `seed` 决定），不经解析。
    fn seed_ocr_cache(engine: &Engine, document: &str, seed: u8) {
        let session = session(engine);
        let lines = json!([
            { "text": OCR_TEXT, "confidence": 0.9, "x": 1, "y": 2, "width": 30, "height": 8 },
            { "text": "第二行", "confidence": 0.8, "x": 1, "y": 12, "width": 20, "height": 8 }
        ])
        .to_string();
        session
            .db
            .write(
                OpSpec::new(AuditAction::Parse, session.via),
                |tx| -> Result<(), SqlError> {
                    parse::insert_ocr_cache_for_tests(tx, document, &[seed; 32], &lines, 2)
                },
            )
            .expect("写缓存");
    }

    fn ocr_cache_stats(engine: &Engine) -> (u64, u64, u64) {
        project_db(engine)
            .read(parse::ocr_cache_stats)
            .expect("读缓存统计")
    }

    /// 项目链上 `ocr_cache_clear` 的事件：（结果，target，detail）。
    fn cache_clear_events(engine: &Engine) -> Vec<(String, Option<String>, Value)> {
        list_events(&project_db(engine))
            .expect("事件")
            .into_iter()
            .filter(|event| event.action == "ocr_cache_clear")
            .map(|event| {
                (
                    event.outcome.clone(),
                    event.target.clone(),
                    event.detail.clone().unwrap_or(Value::Null),
                )
            })
            .collect()
    }

    // REQ: PRS-009（OCR 缓存可以清空，ADR-0038 D86 第 4 点）
    // REQ: LOG-001、LOG-004（清空记一条审计事件，细节只有项数，没有识别出的文字）
    #[test]
    fn prs_009_parse_clear_cache_removes_every_entry_and_audits_only_the_count() {
        let env = Env::new();
        let engine = env.engine();
        ready(&engine);
        let a = import_one(&env, &engine, "扫描件甲.png", "not really a png");
        let b = import_one(&env, &engine, "扫描件乙.png", "not a png either");
        seed_ocr_cache(&engine, &a, 1);
        seed_ocr_cache(&engine, &a, 2);
        seed_ocr_cache(&engine, &b, 3);
        let (entries, lines, bytes) = ocr_cache_stats(&engine);
        assert_eq!((entries, lines), (3, 6));
        assert!(bytes > 0);

        let cleared: ParseCacheCleared = ok(&engine, "parse.clear-cache", json!({}));
        assert_eq!(cleared, ParseCacheCleared { removed: 3 });
        assert_eq!(ocr_cache_stats(&engine), (0, 0, 0));
        // 解析任务与文档不受影响。
        assert_eq!(latest(&engine, &a).0, "queued");
        assert_eq!(latest(&engine, &b).0, "queued");

        // 缓存已经是空的：照常成功，删掉 0 项，同样记一条事件。
        let again: ParseCacheCleared = ok(&engine, "parse.clear-cache", json!({}));
        assert_eq!(again.removed, 0);

        let runtime = engine.runtime().expect("状态");
        let events = cache_clear_events(&engine);
        assert_eq!(
            events,
            [
                (
                    "success".to_string(),
                    Some(runtime.default_project_id.clone()),
                    json!({ "removed": 3 })
                ),
                (
                    "success".to_string(),
                    Some(runtime.default_project_id.clone()),
                    json!({ "removed": 0 })
                ),
            ]
        );
        let notices = engine.take_notices();
        assert!(
            notices.iter().all(|notice| !notice.contains(OCR_TEXT)),
            "{notices:?}"
        );

        // 参数只有 --project：拼错的键是用法错误；不认识的项目照项目选择的规则报错。
        let error = fail(&engine, "parse.clear-cache", json!({ "all": true }));
        assert_eq!(error.code, ErrorCode::Usage);
        let error = fail(
            &engine,
            "parse.clear-cache",
            json!({ "project": "不存在的项目" }),
        );
        assert_eq!(error.code, ErrorCode::NotFound);
    }

    /// 自动抽取要不要跑：排着的分类任务只在有沙箱环境时算（没有时做不了分类，任务留在队列，不为它们登记一次什么也不做的
    /// 长操作、不写审计）；排着的抽取任务总是算。
    // REQ: EXT-003
    #[test]
    fn ext_003_auto_extract_counts_classify_tasks_only_with_a_sandbox() {
        let env = Env::new();
        let engine = env.engine();
        ready(&engine);
        let db = project_db(&engine);
        let due = |sandbox: bool| db.read(|view| auto_extract_due(view, sandbox)).expect("读");
        assert_eq!((due(false), due(true)), (0, 0));
        let session = session(&engine);
        let enqueue = |kind: jobs::JobKind, subject: &str| {
            session
                .db
                .write(
                    OpSpec::new(AuditAction::Import, session.via).target(subject),
                    |tx| -> Result<(), SqlError> {
                        jobs::enqueue_next(tx, kind, subject)?;
                        Ok(())
                    },
                )
                .expect("入队");
        };
        // 只有分类任务：没有沙箱环境时不跑，有时跑。
        enqueue(jobs::JobKind::Classify, "doc-classify");
        assert_eq!((due(false), due(true)), (0, 1));
        // 有抽取任务时总是跑（分类任务在有沙箱环境时一起算）。
        enqueue(jobs::JobKind::Extract, "doc-extract");
        assert_eq!((due(false), due(true)), (1, 2));
    }
}
