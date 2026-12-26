//! `llm` 命令组：模型配置、连通与分档测试、硬件推荐、任务队列与候选（LLM-001、LLM-006、LLM-008、LLM-009、LLM-010；
//! ADR-0041；规范 docs/specs/llm.md；契约在 `clairmap_contracts::llm_cmd`）。
//!
//! # API Key 怎么进来
//!
//! `llm config-add` **没有接收 Key 的参数**（红线 8、LLM-001）：只有 `--api-key-stdin`（从标准输入读一行）与
//! `--api-key-env <变量名>`（从这个环境变量读）两个开关。适配层读入 Key 后经 [`crate::Engine::with_password_input`] 交给引擎，
//! 命令体用 `Engine::take_password_input` 取出（`Zeroizing`，取一次即清）。Key 加密存进全局库（与口令本同样的保护），
//! 不进命令行、参数 JSON、审计细节、日志、错误信息与任何输出；`config-show` 只说有没有 Key。
//!
//! # 没有模型时
//!
//! 一个模型都没配置（0 档）时，`llm run` 入队 0 个、逐项说明跳过原因，以成功结束；其余命令照常。

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::{CommandAdvice, ErrorCode};
use clairmap_contracts::llm_cmd::{
    LlmCandidateList, LlmCandidatesParams, LlmColumnRevokeParams, LlmColumnRevokeResult,
    LlmConfigAddParams, LlmConfigAddResult, LlmConfigChangeResult, LlmConfigDetail, LlmConfigList,
    LlmConfigListParams, LlmConfigRemoveParams, LlmConfigTargetParams, LlmDictionaryRevokeParams,
    LlmDictionaryUndoUpgradeParams, LlmDictionaryUndoUpgradeResult, LlmHardware, LlmHwParams,
    LlmModelDictionaryChange, LlmModelDictionaryList, LlmQueueCancelParams, LlmQueueControlParams,
    LlmQueueParams, LlmQueueReport, LlmRunParams, LlmRunReport, LlmTemplatePreviewParams,
    LlmTemplatePreviewResult, LlmTemplateSaveParams, LlmTemplateSaveResult, LlmTestParams,
    LlmTestReport, MODEL_DICTIONARY_CLEAR_UNKNOWN_EFFECT, MODEL_DICTIONARY_REANALYSIS,
};
use serde_json::{Value, json};

use super::ingest::{read_session, write_session};
use super::{
    ArgSpec, CommandError, CommandSpec, Confirmation, Effect, Example, Group, PROJECT_ARG,
    ProgressEvent, Reply, Scope, YES_ARG,
};
use crate::Engine;
use crate::infra::db::{AuditDetail, DbError, OpSpec};
use crate::modules::llm::config::{self, LlmError};
use crate::modules::llm::run::{self, Models, Progress};
use crate::modules::llm::{hw, probe, template_mapping};
use crate::modules::{extract, project};

pub(super) const GROUPS: &[Group] = &[Group {
    name: "llm",
    summary: "语义分析：配置自己的模型服务（OpenAI 兼容或 Anthropic 协议），测试分档，对文档做分类、表头映射与实体关系抽取（候选）",
}];

const PROTOCOLS: &[&str] = &["openai", "anthropic"];
const KINDS: &[&str] = &["local", "self-hosted", "online"];
const PRIORITIES: &[&str] = &["low", "normal", "high"];

const CONFIG_ADD_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("name", "名称", "配置名：字母、数字与 . _ -，至多 64 个字符，以字母或数字开头").required(),
    ArgSpec::option("protocol", "协议", "接口协议：openai（OpenAI 兼容）或 anthropic")
        .choices(PROTOCOLS)
        .required(),
    ArgSpec::option(
        "base_url",
        "地址",
        "服务的 Base URL，如 http://127.0.0.1:8080/v1（OpenAI 兼容）或 http://127.0.0.1:8080（Anthropic）",
    )
    .required(),
    ArgSpec::option("model", "模型", "模型名（服务端认的名字）").required(),
    ArgSpec::option(
        "kind",
        "去向",
        "去向：local（本机）、self-hosted（自己部署的）、online（在线服务）；不给时按地址推断（回环为 local，私有为 self-hosted，公网必须声明）",
    )
    .choices(KINDS),
    ArgSpec::flag("api_key_stdin", "从标准输入读一行作为 API Key（Key 不经命令行参数传入）"),
    ArgSpec::option("api_key_env", "变量名", "从这个环境变量读 API Key"),
    ArgSpec::option("tier", "档位", "手动指定能力档与可选资源级，如 2B；在线服务固定 4；不给时由 llm test 探测"),
    ArgSpec::option("relation_precision_main", "基点", "关系主集精确率，须与留出集一同给出").integer(),
    ArgSpec::option("relation_precision_holdout", "基点", "关系留出集精确率，须与主集一同给出").integer(),
    ArgSpec::flag("default", "设为缺省配置"),
    ArgSpec::flag("replace", "同名配置已存在时覆盖"),
];

const NAME_ARG: &[ArgSpec] = &[ArgSpec::positional("name", "名称", "配置名").required()];

const CONFIG_REMOVE_ARGS: &[ArgSpec] = &[
    NAME_ARG[0],
    YES_ARG,
    ArgSpec::option("if_config_id", "配置 ID", "要求配置仍是确认时的那条记录"),
];
const DICTIONARY_REVOKE_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag("unknown_only", "清除未知来源登记，继续收集"),
    YES_ARG,
    ArgSpec::option("if_plan", "计划戳", "要求停用对象没有超出确认范围"),
];
const DICTIONARY_UNDO_UPGRADE_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    YES_ARG,
    ArgSpec::option("if_plan", "计划戳", "要求恢复对象没有超出确认范围"),
];

const TEST_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("name", "名称", "配置名；缺省为缺省配置"),
    ArgSpec::option(
        "tier",
        "档位",
        "手动指定能力档与可选资源级（如 2B；仍跑探针）",
    ),
    ArgSpec::option(
        "relation_precision_main",
        "基点",
        "主集关系实测精确率，与留出集同时提供",
    )
    .integer(),
    ArgSpec::option(
        "relation_precision_holdout",
        "基点",
        "留出集关系实测精确率，与主集同时提供",
    )
    .integer(),
    ArgSpec::flag(
        "quick",
        "只测连通、结构化输出与生成速度（几秒），不跑上下文与准确率探针，不自动改档位",
    ),
];

const RUN_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::option(
        "document",
        "文档",
        "要处理的文档：文档 ID 或 8 位以上的前缀",
    ),
    ArgSpec::flag("notes", "处理本项目的短笔记（随手记）"),
    ArgSpec::flag("all", "处理本项目全部已解析的文档（块抽取需要资源级 B/C）"),
    ArgSpec::flag(
        "relation_eval",
        "仅对指定文档的单个抽取任务临时开启关系，用于评测",
    ),
    ArgSpec::flag("compact_eval", "仅对指定文档的单个抽取任务试用紧凑模板"),
    ArgSpec::option("budget", "时长", "只用于 --all，例如 30m 或 8h"),
    ArgSpec::option(
        "task",
        "任务",
        "只跑这些任务，逗号分隔：classify、header_map、note_extract、block_extract、hit_judge；指定后已做过的也重跑，带 --budget 除外",
    ),
    ArgSpec::option("config", "配置", "指定用哪个模型配置；缺省按档位自动选"),
    ArgSpec::option("priority", "优先级", "low、normal（缺省）或 high").choices(PRIORITIES),
    ArgSpec::flag(
        "enqueue_only",
        "只入队，不处理（之后用 llm queue-resume 处理）",
    ),
    ArgSpec::option("note_max_chars", "字数", "短笔记阈值（字符数，缺省 2000）").integer(),
];

const QUEUE_ARGS: &[ArgSpec] = &[PROJECT_ARG, ArgSpec::flag("all", "同时列出最近结束的任务")];
const QUEUE_CONTROL_ARGS: &[ArgSpec] = &[PROJECT_ARG];
const QUEUE_CANCEL_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("job", "任务", "任务 ID 或 8 位以上的前缀；与 --all 二选一"),
    PROJECT_ARG,
    ArgSpec::flag("all", "取消全部没结束的任务"),
];
const CANDIDATES_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("document", "文档", "文档 ID 或 8 位以上的前缀").required(),
    PROJECT_ARG,
    ArgSpec::flag("rejected", "同时列出被落地校验拒绝的候选（带原因）"),
];

const COLUMN_REVOKE_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("document", "文档", "文档 ID 或 8 位以上的前缀").required(),
    ArgSpec::positional(
        "header",
        "表头块",
        "llm candidates 给出的该列表头块的完整 ID",
    )
    .required(),
    PROJECT_ARG,
];

const TEMPLATE_PREVIEW_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("document", "文档", "文档 ID 或 8 位以上的前缀").required(),
    ArgSpec::positional(
        "candidate",
        "列候选",
        "llm candidates 给出的已核对列候选完整 ID",
    )
    .required(),
    PROJECT_ARG,
];

const TEMPLATE_SAVE_ARGS: &[ArgSpec] = &[
    TEMPLATE_PREVIEW_ARGS[0],
    TEMPLATE_PREVIEW_ARGS[1],
    PROJECT_ARG,
    ArgSpec::option(
        "keep_column",
        "列号",
        "加回本表已撤销的一列，从 1 起算，可重复指定",
    )
    .many(),
    ArgSpec::option("drop_column", "列号", "手动排除一列，从 1 起算，可重复指定").many(),
    ArgSpec::option("if_columns", "确认范围", "要求范围与之前取得的确认范围一致"),
];

/// `llm` 命令的定义，顺序即完整帮助中的顺序。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "llm.config-add",
            "加一个模型配置（OpenAI 兼容或 Anthropic 协议）；API Key 从标准输入或环境变量读，不经命令行参数",
            |engine, params: LlmConfigAddParams| config_add(engine, &params).map(Reply::ok),
        )
        .args(CONFIG_ADD_ARGS)
        .examples(&[
            Example {
                note: "本机的 llama.cpp 服务（OpenAI 兼容接口）",
                command: "clairmap llm config-add qwen-4b --protocol openai --base-url http://127.0.0.1:8080/v1 --model qwen3.5-4b",
            },
            Example {
                note: "内网的自托管服务，Key 从环境变量读",
                command: "clairmap llm config-add team-27b --protocol openai --base-url http://10.0.0.8:8000/v1 --model qwen-27b --api-key-env TEAM_LLM_KEY",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Global)
        .audit(&[AuditAction::LlmConfigChange])
        .needs_state()
        .password_input()
        .sample(sample_config_add),
        CommandSpec::engine(
            "llm.config-list",
            "列出模型配置（档位、去向、测得的速度；不显示 API Key）",
            |engine, _params: LlmConfigListParams| config_list(engine).map(Reply::ok),
        )
        .examples(&[Example {
            note: "列出全部模型配置",
            command: "clairmap llm config-list",
        }])
        .effect(Effect::ReadOnly)
        .scope(Scope::Global)
        .needs_state(),
        CommandSpec::engine(
            "llm.config-show",
            "查看一个模型配置：现在解析到的地址类别与提醒",
            |engine, params: LlmConfigTargetParams| config_show(engine, &params).map(Reply::ok),
        )
        .args(NAME_ARG)
        .examples(&[Example {
            note: "查看配置 qwen-4b",
            command: "clairmap llm config-show qwen-4b",
        }])
        .effect(Effect::ReadOnly)
        .scope(Scope::Global)
        .needs_state()
        .sample(sample_config_show),
        CommandSpec::engine(
            "llm.config-default",
            "设为缺省配置（llm test 不给名字时用它；路由同档时优先）",
            |engine, params: LlmConfigTargetParams| config_default(engine, &params).map(Reply::ok),
        )
        .args(NAME_ARG)
        .examples(&[Example {
            note: "把 qwen-4b 设为缺省",
            command: "clairmap llm config-default qwen-4b",
        }])
        .effect(Effect::Write)
        .scope(Scope::Global)
        .audit(&[AuditAction::LlmConfigChange])
        .needs_state()
        .sample(sample_config_default),
        CommandSpec::engine(
            "llm.config-remove",
            "删除一个模型配置（连同加密存放的 API Key）",
            |engine, params: LlmConfigRemoveParams| config_remove(engine, &params).map(Reply::ok),
        )
        .args(CONFIG_REMOVE_ARGS)
        .examples(&[Example {
            note: "删除配置 qwen-4b",
            command: "clairmap llm config-remove qwen-4b --yes",
        }])
        .effect(Effect::Destructive)
        .scope(Scope::Global)
        .audit(&[AuditAction::LlmConfigChange])
        .needs_state()
        .sample(sample_config_remove)
        .confirm(config_remove_confirmation),
        CommandSpec::engine(
            "llm.test",
            "测试模型服务：连通、结构化输出、速度、上下文与准确率，按结果写回档位（只发内置的虚构文本）",
            llm_test,
        )
        .args(TEST_ARGS)
        .examples(&[
            Example {
                note: "完整测试缺省配置并写回档位（一档小模型约需几分钟）",
                command: "clairmap llm test",
            },
            Example {
                note: "只测连通",
                command: "clairmap llm test qwen-4b --quick",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Global)
        .audit(&[AuditAction::LlmCall, AuditAction::LlmConfigChange])
        .needs_state()
        .sample(sample_test),
        CommandSpec::engine(
            "llm.hw",
            "看本机硬件能跑哪一档的模型，并给出推荐的模型规格",
            |engine, _params: LlmHwParams| {
                // 与其他 llm 命令一样先加载状态（首次运行即初始化，PLT-005）；硬件探测本身不读写任何库。
                engine.runtime()?;
                Ok(Reply::ok(hw_report()))
            },
        )
        .examples(&[Example {
            note: "查看本机能跑哪一档",
            command: "clairmap llm hw",
        }])
        .effect(Effect::ReadOnly)
        .scope(Scope::Global)
        .needs_state()
        .with_advice(hw_advice),
        CommandSpec::engine(
            "llm.run",
            "对文档或短笔记做语义分析：入队后按档位选模型逐块处理，结果是带原文位置的候选",
            |engine, params: LlmRunParams| llm_run(engine, &params).map(Reply::ok),
        )
        .args(RUN_ARGS)
        .examples(&[
            Example {
                note: "分析一个文档（分类、表头映射与块抽取）",
                command: "clairmap llm run --document 0190aaaa",
            },
            Example {
                note: "处理全部短笔记",
                command: "clairmap llm run --notes",
            },
            Example {
                note: "只做分类，换一个配置重跑",
                command: "clairmap llm run --document 0190aaaa --task classify --config team-27b",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[
            AuditAction::LlmQueueChange,
            AuditAction::LlmCall,
            AuditAction::GraphProject,
            AuditAction::Extract,
        ])
        .needs_state()
        .sample(sample_run),
        CommandSpec::engine(
            "llm.queue",
            "查看本项目的语义分析队列：任务、进度与剩余时间",
            |engine, params: LlmQueueParams| llm_queue(engine, &params).map(Reply::ok),
        )
        .args(QUEUE_ARGS)
        .examples(&[Example {
            note: "查看队列",
            command: "clairmap llm queue",
        }])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state(),
        CommandSpec::engine(
            "llm.queue-pause",
            "暂停本项目的语义分析队列（正在处理的块做完后停下，未完成的任务恢复后从第 0 块重做）",
            |engine, params: LlmQueueControlParams| queue_pause(engine, &params).map(Reply::ok),
        )
        .args(QUEUE_CONTROL_ARGS)
        .examples(&[Example {
            note: "暂停队列",
            command: "clairmap llm queue-pause",
        }])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::LlmQueueChange])
        .needs_state()
        .sample(sample_project_only),
        CommandSpec::engine(
            "llm.queue-resume",
            "恢复本项目的语义分析队列并接着处理",
            |engine, params: LlmQueueControlParams| queue_resume(engine, &params).map(Reply::ok),
        )
        .args(QUEUE_CONTROL_ARGS)
        .examples(&[Example {
            note: "恢复并处理",
            command: "clairmap llm queue-resume",
        }])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[
            AuditAction::LlmQueueChange,
            AuditAction::LlmCall,
            AuditAction::GraphProject,
            AuditAction::Extract,
        ])
        .needs_state()
        .sample(sample_queue_resume),
        CommandSpec::engine(
            "llm.queue-cancel",
            "取消一个或全部没结束的语义分析任务（正在进行的调用会中止）",
            |engine, params: LlmQueueCancelParams| queue_cancel(engine, &params).map(Reply::ok),
        )
        .args(QUEUE_CANCEL_ARGS)
        .examples(&[Example {
            note: "取消全部",
            command: "clairmap llm queue-cancel --all",
        }])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::LlmQueueChange])
        .needs_state()
        .sample(sample_cancel_all),
        CommandSpec::engine(
            "llm.candidates",
            "查看一个文档的语义分析候选（带原文位置、模型与模板版本；完整生产抽取的合规软实体另发布为提及）",
            |engine, params: LlmCandidatesParams| llm_candidates(engine, &params).map(Reply::ok),
        )
        .args(CANDIDATES_ARGS)
        .examples(&[Example {
            note: "查看文档的候选",
            command: "clairmap llm candidates 0190aaaa",
        }])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .sample(sample_candidates),
        CommandSpec::engine(
            "llm.dictionary-list",
            "查看项目模型词表及词条状态",
            |engine, params: LlmQueueControlParams| model_dictionary_list(engine, params.project.as_deref()).map(Reply::ok),
        )
        .args(QUEUE_CONTROL_ARGS)
        .examples(&[Example {note: "查看项目模型词表", command: "clairmap llm dictionary-list"}])
        .effect(Effect::ReadOnly).scope(Scope::Project).needs_state()
        .sample(sample_project_only),
        CommandSpec::engine(
            "llm.dictionary-revoke",
            "撤销整个项目的模型词表，或清除未知来源登记",
            |engine, params: LlmDictionaryRevokeParams| {
                if params.unknown_only {
                    model_dictionary_revoke_unknown(engine, &params)
                } else if engine.via == Via::Mcp {
                    Err(CommandError::new(ErrorCode::Denied, "MCP 只允许清除未知来源登记"))
                } else {
                    model_dictionary_change(engine, params.project.as_deref(), false)
                }.map(Reply::ok)
            },
        )
        .mcp("llm_dictionary_revoke_unknown")
        .args(DICTIONARY_REVOKE_ARGS)
        .examples(&[
            Example {note: "撤销整个项目的模型词表层", command: "clairmap llm dictionary-revoke --yes"},
            Example {note: "清除未知来源登记", command: "clairmap llm dictionary-revoke --unknown-only"},
        ])
        .effect(Effect::Destructive).scope(Scope::Project).audit(&[AuditAction::RuleChange]).needs_state()
        .sample(|engine, scratch| {
            sample_project_only(engine, scratch);
            json!({ "yes": true })
        })
        .confirm(dictionary_revoke_confirmation),
        CommandSpec::engine(
            "llm.dictionary-undo-upgrade",
            "恢复升级自动停用的模型词条为来源未知",
            |engine, params: LlmDictionaryUndoUpgradeParams| model_dictionary_undo_upgrade(engine, &params).map(Reply::ok),
        )
        .mcp("llm_dictionary_undo_upgrade")
        .args(DICTIONARY_UNDO_UPGRADE_ARGS)
        .examples(&[Example {note: "撤回升级停用", command: "clairmap llm dictionary-undo-upgrade --yes"}])
        .effect(Effect::Destructive).scope(Scope::Project).audit(&[AuditAction::RuleChange]).needs_state()
        .sample(|engine, scratch| {
            sample_project_only(engine, scratch);
            json!({"yes": true})
        })
        .confirm(dictionary_undo_upgrade_confirmation),
        CommandSpec::engine(
            "llm.dictionary-resume",
            "恢复自动收集模型词表，不恢复已经撤销的词条",
            |engine, params: LlmQueueControlParams| model_dictionary_change(engine, params.project.as_deref(), true).map(Reply::ok),
        )
        .args(QUEUE_CONTROL_ARGS)
        .examples(&[Example {note: "从后续分析恢复收集项目词表", command: "clairmap llm dictionary-resume"}])
        .effect(Effect::Write).scope(Scope::Project).audit(&[AuditAction::RuleChange]).needs_state()
        .sample(sample_project_only),
        CommandSpec::engine(
            "llm.column-revoke",
            "撤销一列的模型提及并恢复该列规则命中的基础置信度",
            |engine, params: LlmColumnRevokeParams| column_revoke(engine, &params).map(Reply::ok),
        )
        .args(COLUMN_REVOKE_ARGS)
        .examples(&[Example { note: "撤销一列已应用的表头映射", command: "clairmap llm column-revoke doc_0192f3c1 blk_0192f3c17a2e7b108c3d5e4f60718293" }])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::LlmQueueChange, AuditAction::GraphProject])
        .needs_state()
        .sample(|engine, scratch| {
            let mut args = sample_candidates(engine, scratch);
            args["header"] = json!("blk_00000000000000000000000000000000");
            args
        }),
        CommandSpec::engine(
            "llm.template-preview",
            "预览表格映射模板默认保存与去掉的列",
            |engine, params: LlmTemplatePreviewParams| template_preview(engine, &params).map(Reply::ok),
        )
        .args(TEMPLATE_PREVIEW_ARGS)
        .examples(&[Example { note: "查看拟从模板去掉的已撤销列", command: "clairmap llm template-preview doc_0192f3c1 0192f3c1-7a2e-7b10-8c3d-5e4f60718293" }])
        .scope(Scope::Project)
        .local_only()
        .needs_state()
        .sample(|engine, _| sample_template_save(engine)),
        CommandSpec::engine(
            "llm.template-save",
            "经本人确认，将指定表格已核对的表头映射保存为本项目模板",
            |engine, params: LlmTemplateSaveParams| template_save(engine, &params).map(Reply::ok),
        )
        .args(TEMPLATE_SAVE_ARGS)
        .examples(&[Example { note: "在交互终端确认保存该候选所属表格的映射", command: "clairmap llm template-save doc_0192f3c1 0192f3c1-7a2e-7b10-8c3d-5e4f60718293" }])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::LlmQueueChange])
        .needs_state()
        .human_confirm(template_confirmation)
        .sample(|engine, _| sample_template_save(engine)),
    ]
}

// ---------------------------------------------------------------------------------------------
// 一致性测试用的示例参数
// ---------------------------------------------------------------------------------------------

/// 示例配置：回环地址上的 discard 端口（没有服务，连不上；加配置不连接）。
fn sample_config(name: &str) -> Value {
    json!({
        "name": name,
        "protocol": "openai",
        "base_url": "http://127.0.0.1:9/v1",
        "model": "sample-model",
        "tier": 1,
    })
}

fn sample_config_add(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    sample_config("sample-a")
}

fn sample_config_default(engine: &Engine, _scratch: &std::path::Path) -> Value {
    for name in ["sample-a", "sample-b"] {
        engine
            .run_command("llm.config-add", sample_config(name))
            .expect("先加示例配置");
    }
    json!({ "name": "sample-b" })
}

fn sample_config_remove(engine: &Engine, _scratch: &std::path::Path) -> Value {
    engine
        .run_command("llm.config-add", sample_config("sample-a"))
        .expect("先加示例配置");
    json!({ "name": "sample-a", "yes": true })
}

fn sample_config_show(engine: &Engine, _scratch: &std::path::Path) -> Value {
    engine
        .run_command("llm.config-add", sample_config("sample-a"))
        .expect("先加示例配置");
    json!({ "name": "sample-a" })
}

/// `llm candidates` 的示例：导入一个文本文件（不解析），取它的文档编号；还没有候选，结果是空表。
fn sample_candidates(engine: &Engine, scratch: &std::path::Path) -> Value {
    let dir = scratch.join("llm-sample");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("甲.txt"), "示例内容甲");
    let report = engine
        .run_command(
            "import",
            json!({ "paths": [dir.display().to_string()], "no_parse": true }),
        )
        .map_or(Value::Null, |reply| reply.data);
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

/// `llm test` 的示例：连不上（discard 端口），命令以 `CHECK_FAILED` 结束，但连通测试的调用照样记了审计。
fn sample_test(engine: &Engine, _scratch: &std::path::Path) -> Value {
    engine
        .run_command("llm.config-add", sample_config("sample-a"))
        .expect("先加示例配置");
    json!({ "name": "sample-a", "quick": true })
}

fn sample_run(engine: &Engine, _scratch: &std::path::Path) -> Value {
    let _ = engine.run_command("project.create", json!({ "name": "示例项目" }));
    json!({ "notes": true })
}

fn sample_project_only(engine: &Engine, _scratch: &std::path::Path) -> Value {
    let _ = engine.run_command("project.create", json!({ "name": "示例项目" }));
    json!({})
}

fn sample_queue_resume(engine: &Engine, _scratch: &std::path::Path) -> Value {
    let _ = engine.run_command("project.create", json!({ "name": "示例项目" }));
    engine
        .run_command("llm.queue-pause", json!({}))
        .expect("先暂停");
    json!({})
}

fn sample_cancel_all(engine: &Engine, _scratch: &std::path::Path) -> Value {
    let _ = engine.run_command("project.create", json!({ "name": "示例项目" }));
    json!({ "all": true })
}

// ---------------------------------------------------------------------------------------------
// 错误映射
// ---------------------------------------------------------------------------------------------

/// 语义分析的失败 → 命令层错误。文字不含 Key、地址与资料内容。
fn llm_error(error: LlmError) -> CommandError {
    match error {
        LlmError::Usage(message) => CommandError::usage(message),
        LlmError::NotFound(message) => CommandError::new(ErrorCode::NotFound, message).with_advice(
            CommandAdvice::new("llm.list_configs", "可查看已保存的模型配置。"),
        ),
        LlmError::Conflict(message) => CommandError::new(ErrorCode::Conflict, message),
        LlmError::Denied { message, .. } => CommandError::new(ErrorCode::Denied, message),
        LlmError::Unavailable(message) => CommandError::new(ErrorCode::CheckFailed, message)
            .with_advice(CommandAdvice::new(
                "llm.test_quick",
                "确认模型服务已启动且地址与模型名正确，再做快速测试。",
            )),
        LlmError::Sql(error) if error.is_integrity() => {
            super::project::command_error(project::ProjectError::Sql(error))
        }
        LlmError::Sql(error) => {
            CommandError::new(ErrorCode::Internal, format!("数据库操作失败：{error}"))
        }
        LlmError::Db(message) => CommandError::new(ErrorCode::Internal, message),
    }
}

impl From<LlmError> for CommandError {
    fn from(error: LlmError) -> Self {
        llm_error(error)
    }
}

// ---------------------------------------------------------------------------------------------
// 命令体：配置
// ---------------------------------------------------------------------------------------------

fn config_add(
    engine: &Engine,
    params: &LlmConfigAddParams,
) -> Result<LlmConfigAddResult, CommandError> {
    let wants_key = params.api_key_stdin || params.api_key_env.is_some();
    if params.api_key_stdin && params.api_key_env.is_some() {
        return Err(CommandError::usage(
            "--api-key-stdin 与 --api-key-env 二选一",
        ));
    }
    // Key 由适配层经 `Engine::with_password_input` 交来（取一次即清）；要了 Key 却没收到是用法错误。
    let key = engine.take_password_input();
    let key =
        match (wants_key, key) {
            (true, Some(key)) => Some(key),
            (true, None) => {
                return Err(CommandError::usage("没有收到 API Key").with_advice(
                    CommandAdvice::new("llm.provide_key", "请通过安全输入提供 API Key。"),
                ));
            }
            (false, _) => None,
        };
    let runtime = engine.runtime()?;
    Ok(config::add(&runtime.global, runtime.via, params, key)?)
}

fn config_list(engine: &Engine) -> Result<LlmConfigList, CommandError> {
    let runtime = engine.runtime()?;
    Ok(config::list(&runtime.global)?)
}

fn config_show(
    engine: &Engine,
    params: &LlmConfigTargetParams,
) -> Result<LlmConfigDetail, CommandError> {
    let runtime = engine.runtime()?;
    Ok(config::show(&runtime.global, &params.name)?)
}

fn config_default(
    engine: &Engine,
    params: &LlmConfigTargetParams,
) -> Result<LlmConfigChangeResult, CommandError> {
    let runtime = engine.runtime()?;
    Ok(config::set_default(
        &runtime.global,
        runtime.via,
        &params.name,
    )?)
}

fn config_remove(
    engine: &Engine,
    params: &LlmConfigRemoveParams,
) -> Result<LlmConfigChangeResult, CommandError> {
    let runtime = engine.runtime()?;
    Ok(config::remove(
        &runtime.global,
        runtime.via,
        &params.name,
        params.if_config_id.as_deref(),
    )?)
}

fn config_remove_confirmation(
    engine: &Engine,
    params: &Value,
) -> Result<Confirmation, CommandError> {
    let params: LlmConfigRemoveParams = serde_json::from_value(params.clone())
        .map_err(|_| CommandError::usage("模型配置删除参数无效"))?;
    let runtime = engine.runtime()?;
    let row = config::removal_target(
        &runtime.global,
        &params.name,
        params.if_config_id.as_deref(),
    )?;
    let key_effect = if row.has_api_key {
        "加密保存的 API Key 会一同删除。"
    } else {
        "这套配置没有保存 API Key。"
    };
    Ok(Confirmation {
        text: format!(
            "将删除模型配置「{}」。{key_effect} 删除后无法恢复。",
            row.name
        ),
        params: json!({"name": row.name, "if_config_id": row.config_id, "yes": params.yes}),
    })
}

fn dictionary_revoke_confirmation(
    engine: &Engine,
    params: &Value,
) -> Result<Confirmation, CommandError> {
    let params: LlmDictionaryRevokeParams = serde_json::from_value(params.clone())
        .map_err(|_| CommandError::usage("模型词表撤销参数无效"))?;
    let (runtime, current) = super::project::target(engine, params.project.as_deref())?;
    let record = current.record;
    let name = record
        .attrs
        .project_name
        .as_deref()
        .map(crate::text::safe_display);
    let target = name.map_or_else(
        || record.id.clone(),
        |name| format!("「{name}」（{}）", record.id),
    );
    if params.unknown_only {
        if record.state == project::ProjectState::Archived {
            return Err(CommandError::new(
                ErrorCode::Denied,
                "归档项目只读，请先解归档",
            ));
        }
        let env = runtime.project_env();
        let session = project::open_session_for_read(&env, &record.id)
            .map_err(super::project::command_error)?;
        let plan = session
            .db
            .read(extract::unknown_model_revoke_plan)
            .map_err(LlmError::from)?;
        let if_plan =
            pin_unknown_dictionary_revoke(&session, plan.stopping(), params.if_plan.as_deref())?;
        let stopped = plan.stopping().count();
        let discarded = plan.discarded;
        return Ok(Confirmation {
            text: format!(
                "项目 {target} 将清除 {discarded} 条未知来源登记，预计只停用 {stopped} 条旧词条。{MODEL_DICTIONARY_CLEAR_UNKNOWN_EFFECT}恢复收集无法找回已清除的旧登记。{MODEL_DICTIONARY_REANALYSIS}"
            ),
            params: json!({"project": record.id, "unknown_only": true, "yes": params.yes, "if_plan": if_plan}),
        });
    }
    Ok(Confirmation {
        text: format!(
            "将停止项目 {target} 的模型词表自动收集，并撤销现有模型词条。恢复收集后，已撤销的词条也无法恢复。"
        ),
        params: json!({"project": record.id, "yes": params.yes}),
    })
}

/// `llm test`：没连上时以带报告的失败结束（`CHECK_FAILED`；闸门拒绝为 `DENIED`），报告里是失败的 `connect` 探针。
fn llm_test(engine: &Engine, params: LlmTestParams) -> Result<Reply<LlmTestReport>, CommandError> {
    let runtime = engine.runtime()?;
    let interrupt = engine.interrupt();
    let (report, failure) = probe::test(
        &runtime.global,
        runtime.via,
        &params,
        interrupt.as_deref(),
        &|completed, total| engine.emit_progress(ProgressEvent::analyzing(completed, total, 0)),
    )?;
    Ok(match failure {
        None => Reply::ok(report),
        Some(error) => {
            let mut error = llm_error(error);
            if let Some(advice) = &mut error.advice
                && advice.code == "llm.test_quick"
            {
                advice
                    .params
                    .insert("config".into(), json!(report.config.name));
            }
            Reply::failed(report, error.info())
        }
    })
}

fn hw_report() -> LlmHardware {
    hw::report()
}

fn hw_advice(data: &Value) -> Vec<CommandAdvice> {
    let mut advice = vec![CommandAdvice::new(
        "llm.configure_self_hosted",
        "可添加自托管的模型服务。",
    )];
    if data
        .get("suggested_tier")
        .and_then(Value::as_u64)
        .is_some_and(|tier| tier > 0)
    {
        advice.push(CommandAdvice::new(
            "llm.test_needed",
            "测试模型并根据结果写入档位。",
        ));
    }
    advice
}

// ---------------------------------------------------------------------------------------------
// 命令体：队列
// ---------------------------------------------------------------------------------------------

fn progress_sink(engine: &Engine) -> impl Fn(Progress) + Sync + '_ {
    move |progress: Progress| {
        if progress.warming_up {
            engine.push_notices(vec![
                "模型首次调用暂时失败，服务可能在加载模型，稍后重试。".into(),
            ]);
            return;
        }
        engine.emit_progress(ProgressEvent::analyzing(
            progress.done,
            progress.total,
            progress.remaining_secs.unwrap_or(0),
        ));
    }
}

fn llm_run(engine: &Engine, params: &LlmRunParams) -> Result<LlmRunReport, CommandError> {
    let (runtime, session) = write_session(
        engine,
        params.project.as_deref(),
        AuditAction::LlmQueueChange,
    )?;
    session
        .db
        .read(extract::check_model_dictionary)
        .map_err(super::extract::store_failure)?;
    let mut models = Models::load(&runtime.global)?;
    let options = super::extract::model_ruleset_options(&models);
    let refresh = || refresh_model_extraction(engine, &session, &runtime, options);
    if !params.relation_eval && !params.compact_eval {
        models.extraction = Some(run::ExtractionMaintenance {
            options,
            refresh: &refresh,
        });
    }
    models.on_extract_commit = Some(&super::pipeline::publish_model);
    let sink = progress_sink(engine);
    let report = run::run(&session, &models, params, &sink)?;
    // 消费中途暂停时，已经完成的任务仍可能提交了提及。
    if !params.enqueue_only && !report.busy && (!report.paused || !report.results.is_empty()) {
        super::extract::maintain_graph(
            engine,
            &session,
            &runtime,
            false,
            options,
            engine.interrupt().as_deref(),
        );
    }
    Ok(report)
}

fn refresh_model_extraction(
    engine: &Engine,
    session: &crate::modules::project::ProjectSession,
    runtime: &crate::runtime::Runtime,
    options: crate::modules::extract::RulesetOptions,
) -> bool {
    super::extract::run_extract(
        engine,
        session,
        runtime,
        clairmap_contracts::extract_cmd::ExtractTrigger::Auto,
        crate::modules::extract::ExtractScope::Stale,
        None,
        options,
    )
    .is_ok_and(|summary| !summary.interrupted)
}

fn llm_queue(engine: &Engine, params: &LlmQueueParams) -> Result<LlmQueueReport, CommandError> {
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let models = Models::load(&runtime.global)?;
    Ok(run::queue_report(&session, &models, params.all, 0)?)
}

fn queue_pause(
    engine: &Engine,
    params: &LlmQueueControlParams,
) -> Result<LlmQueueReport, CommandError> {
    let (runtime, session) = write_session(
        engine,
        params.project.as_deref(),
        AuditAction::LlmQueueChange,
    )?;
    let changed = run::set_paused(&session, true)?;
    let models = Models::load(&runtime.global)?;
    Ok(run::queue_report(
        &session,
        &models,
        false,
        u32::from(changed),
    )?)
}

fn queue_resume(
    engine: &Engine,
    params: &LlmQueueControlParams,
) -> Result<LlmQueueReport, CommandError> {
    let (runtime, session) = write_session(
        engine,
        params.project.as_deref(),
        AuditAction::LlmQueueChange,
    )?;
    session
        .db
        .read(extract::check_model_dictionary)
        .map_err(super::extract::store_failure)?;
    let mut models = Models::load(&runtime.global)?;
    let options = super::extract::model_ruleset_options(&models);
    let refresh = || refresh_model_extraction(engine, &session, &runtime, options);
    models.extraction = Some(run::ExtractionMaintenance {
        options,
        refresh: &refresh,
    });
    models.on_extract_commit = Some(&super::pipeline::publish_model);
    let sink = progress_sink(engine);
    let report = run::resume(&session, &models, &sink)?;
    super::extract::maintain_graph(
        engine,
        &session,
        &runtime,
        false,
        options,
        engine.interrupt().as_deref(),
    );
    Ok(report)
}

fn queue_cancel(
    engine: &Engine,
    params: &LlmQueueCancelParams,
) -> Result<LlmQueueReport, CommandError> {
    let (runtime, session) = write_session(
        engine,
        params.project.as_deref(),
        AuditAction::LlmQueueChange,
    )?;
    let cancelled = run::cancel(&session, params.job.as_deref(), params.all)?;
    let models = Models::load(&runtime.global)?;
    Ok(run::queue_report(&session, &models, false, cancelled)?)
}

fn llm_candidates(
    engine: &Engine,
    params: &LlmCandidatesParams,
) -> Result<LlmCandidateList, CommandError> {
    let (_runtime, session) = read_session(engine, params.project.as_deref())?;
    Ok(run::candidates(
        &session,
        &params.document,
        params.rejected,
    )?)
}

fn sample_template_save(engine: &Engine) -> Value {
    #[cfg(any(test, feature = "test-support"))]
    {
        let reply = engine
            .run_command("note.add", json!({"text": "表头映射示例"}))
            .expect("创建示例文档");
        let document = reply.data["document_id"].as_str().expect("示例文档 ID");
        let (_, session) =
            write_session(engine, None, AuditAction::LlmQueueChange).expect("示例项目");
        let candidate =
            template_mapping::seed_confirmable_header(&session, document).expect("准备表头候选");
        json!({"document": document, "candidate": candidate})
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        let _ = engine;
        json!({"document": "doc_00000000", "candidate": "0192f3c1-7a2e-7b10-8c3d-5e4f60718293"})
    }
}

fn template_confirmation(
    engine: &Engine,
    args: &Value,
) -> Result<Option<Confirmation>, CommandError> {
    let params: LlmTemplateSaveParams = serde_json::from_value(args.clone())
        .map_err(|_| CommandError::usage("模板保存参数无效，需要文档 ID 和完整的列候选 ID"))?;
    template_mapping::validate_candidate_id(&params.candidate)?;
    let (_, session) = read_session(engine, params.project.as_deref())?;
    let document = run::resolve_document(&session, &params.document)?;
    let (text, scope) = template_mapping::confirmation_text(&session, &document, &params)?;
    Ok(Some(Confirmation {
        text,
        params: json!({
            "project": session.id, "document": document, "candidate": params.candidate,
            "keep_column": params.keep_column, "drop_column": params.drop_column, "if_columns": scope,
        }),
    }))
}

fn template_preview(
    engine: &Engine,
    params: &LlmTemplatePreviewParams,
) -> Result<LlmTemplatePreviewResult, CommandError> {
    template_mapping::validate_candidate_id(&params.candidate)?;
    let (_, session) = read_session(engine, params.project.as_deref())?;
    let document = run::resolve_document(&session, &params.document)?;
    Ok(template_mapping::preview(
        &session,
        &document,
        &params.candidate,
    )?)
}

fn template_save(
    engine: &Engine,
    params: &LlmTemplateSaveParams,
) -> Result<LlmTemplateSaveResult, CommandError> {
    let (_, session) = write_session(
        engine,
        params.project.as_deref(),
        AuditAction::LlmQueueChange,
    )?;
    let document = run::resolve_document(&session, &params.document)?;
    Ok(template_mapping::save_confirmed(
        &session, &document, params,
    )?)
}

fn column_revoke(
    engine: &Engine,
    params: &LlmColumnRevokeParams,
) -> Result<LlmColumnRevokeResult, CommandError> {
    if params.header.len() != 36
        || !params
            .header
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(CommandError::new(ErrorCode::Usage, "需要完整的表头块 ID"));
    }
    let (runtime, session) = write_session(
        engine,
        params.project.as_deref(),
        AuditAction::LlmQueueChange,
    )?;
    let document = run::resolve_document(&session, &params.document)?;
    // 与队列消费同一个独占操作键，撤销不会被已在运行的表头任务悄悄覆盖。
    let spec = OpSpec::new(AuditAction::LlmQueueChange, session.via)
        .target(session.id.clone())
        .detail(AuditDetail::new().label("op", "column_revoke"))
        .exclusive();
    let mut op = session.db.begin_op(spec).map_err(|error| match error {
        DbError::OpConflict => {
            LlmError::Conflict("项目的语义分析队列正在消费，请结束或暂停后再撤销".into())
        }
        other => LlmError::Db(other.to_string()),
    })?;
    // 写入与收尾审计同一事务。
    let mut retired = 0;
    op.finish_by_ref_with(
        AuditDetail::new().label("op", "column_revoke"),
        |tx| -> Result<(), LlmError> {
            retired = extract::revoke_model_column(
                tx,
                &document,
                &params.header,
                Some(&super::pipeline::publish_model),
            )?;
            template_mapping::record_column_revocation(tx, &document, &params.header)?;
            Ok(())
        },
    )
    .map_err(LlmError::from)?;
    if let Ok(options) = super::extract::ruleset_options(&runtime) {
        super::extract::maintain_graph(
            engine,
            &session,
            &runtime,
            false,
            options,
            engine.interrupt().as_deref(),
        );
    }
    Ok(LlmColumnRevokeResult { retired })
}

fn model_dictionary_list(
    engine: &Engine,
    selected: Option<&str>,
) -> Result<LlmModelDictionaryList, CommandError> {
    let (runtime, current) = super::project::target(engine, selected)?;
    let env = runtime.project_env();
    let id = &current.record.id;
    let result = if current.record.state == project::ProjectState::Archived {
        project::open_project_db_read_only(&env, id)
            .map_err(super::project::command_error)?
            .read(|view| extract::model_dictionary_list(view, id))
    } else {
        project::open_session_for_read(&env, id)
            .map_err(super::project::command_error)?
            .db
            .read(|view| extract::model_dictionary_list(view, id))
    };
    Ok(result.map_err(LlmError::from)?)
}

fn model_dictionary_change(
    engine: &Engine,
    project: Option<&str>,
    resume: bool,
) -> Result<LlmModelDictionaryChange, CommandError> {
    let (_, session) = write_session(engine, project, AuditAction::RuleChange)?;
    let detail = AuditDetail::new().label(
        "op",
        if resume {
            "model_dictionary_resume"
        } else {
            "model_dictionary_revoke"
        },
    );
    let changed = session
        .db
        .write(
            OpSpec::new(AuditAction::RuleChange, session.via)
                .target(session.id.clone())
                .detail(detail),
            |tx| -> Result<bool, LlmError> {
                Ok(if resume {
                    extract::resume_model_dictionary(tx)?
                } else {
                    extract::revoke_model_dictionary(tx)?
                })
            },
        )
        .map_err(LlmError::from)?;
    Ok(LlmModelDictionaryChange {
        revoked: !resume,
        changed,
        stopped_unknown: None,
        discarded_unknown: None,
    })
}

fn pin_unknown_dictionary_revoke<'a>(
    session: &project::ProjectSession,
    stopping: impl Iterator<Item = (&'a str, &'a str)>,
    provided: Option<&str>,
) -> Result<String, LlmError> {
    super::lifecycle::pinned_model_term_plan(
        session,
        ("unknown-model-dictionary", "unknown-model-term"),
        &session.id,
        &(),
        stopping,
        provided,
    )
    .map_err(|error| {
        if matches!(error, crate::modules::ingest::IngestError::Conflict { .. }) {
            LlmError::Conflict("停用计划已变化，请重新预览后再确认".into())
        } else {
            LlmError::Db(error.to_string())
        }
    })
}

fn model_dictionary_revoke_unknown(
    engine: &Engine,
    params: &LlmDictionaryRevokeParams,
) -> Result<LlmModelDictionaryChange, CommandError> {
    let (_, session) = write_session(engine, params.project.as_deref(), AuditAction::RuleChange)?;
    const OP: &str = "model_dictionary_revoke_unknown";
    session
        .db
        .write(
            OpSpec::new(AuditAction::RuleChange, session.via)
                .target(session.id.clone())
                .detail(AuditDetail::new().label("op", OP)),
            |tx| -> Result<LlmModelDictionaryChange, LlmError> {
                let plan = extract::unknown_model_revoke_plan(&tx.query_view())?;
                if let Some(stamp) = params.if_plan.as_deref() {
                    pin_unknown_dictionary_revoke(&session, plan.stopping(), Some(stamp))?;
                }
                let (stopped, discarded) = plan.apply(tx)?;
                let revoked = extract::model_dictionary_revoked(&tx.query_view())?;
                tx.set_detail(
                    AuditDetail::new()
                        .label("op", OP)
                        .count("stopped", stopped)
                        .count("unknown_discarded", discarded),
                );
                Ok(LlmModelDictionaryChange {
                    revoked,
                    changed: discarded > 0,
                    stopped_unknown: Some(stopped),
                    discarded_unknown: Some(discarded),
                })
            },
        )
        .map_err(|error| LlmError::from(error).into())
}

fn pin_dictionary_upgrade_undo<'a>(
    session: &project::ProjectSession,
    restoring: impl Iterator<Item = (&'a str, &'a str)>,
    provided: Option<&str>,
) -> Result<String, LlmError> {
    super::lifecycle::pinned_model_term_plan(
        session,
        ("undo-model-dictionary-upgrade", "restoring-model-term"),
        &session.id,
        &(),
        restoring,
        provided,
    )
    .map_err(|error| {
        if matches!(error, crate::modules::ingest::IngestError::Conflict { .. }) {
            LlmError::Conflict("恢复计划已变化，请重新预览后再确认".into())
        } else {
            LlmError::Db(error.to_string())
        }
    })
}

fn dictionary_undo_upgrade_confirmation(
    engine: &Engine,
    params: &Value,
) -> Result<Confirmation, CommandError> {
    let params: LlmDictionaryUndoUpgradeParams = serde_json::from_value(params.clone())
        .map_err(|_| CommandError::usage("撤回升级停用的参数无效"))?;
    let (runtime, target) = super::project::target(engine, params.project.as_deref())?;
    let record = target.record;
    if record.state == project::ProjectState::Archived {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "归档项目只读，请先解归档",
        ));
    }
    let session = project::open_session_for_read(&runtime.project_env(), &record.id)
        .map_err(super::project::command_error)?;
    let plan = session
        .db
        .read(extract::plan_model_dictionary_upgrade_undo)
        .map_err(LlmError::from)?;
    let if_plan =
        pin_dictionary_upgrade_undo(&session, plan.restoring(), params.if_plan.as_deref())?;
    let count = plan.restoring().count();
    Ok(Confirmation {
        text: format!(
            "项目 {} 预计最多恢复 {count} 条升级时停用的旧词条，登记为来源未知，可能重新产生抽取命中。{}",
            record.id,
            clairmap_contracts::llm_cmd::UPGRADE_UNDO_MAY_SHRINK
        ),
        params: json!({"project": record.id, "yes": params.yes, "if_plan": if_plan}),
    })
}

fn model_dictionary_undo_upgrade(
    engine: &Engine,
    params: &LlmDictionaryUndoUpgradeParams,
) -> Result<LlmDictionaryUndoUpgradeResult, CommandError> {
    let (_, session) = write_session(engine, params.project.as_deref(), AuditAction::RuleChange)?;
    const OP: &str = "model_dictionary_undo_upgrade";
    session
        .db
        .write(
            OpSpec::new(AuditAction::RuleChange, session.via)
                .target(&session.id)
                .detail(AuditDetail::new().label("op", OP)),
            |tx| -> Result<LlmDictionaryUndoUpgradeResult, LlmError> {
                let plan = extract::plan_model_dictionary_upgrade_undo(&tx.query_view())?;
                if let Some(stamp) = params.if_plan.as_deref() {
                    pin_dictionary_upgrade_undo(&session, plan.restoring(), Some(stamp))?;
                }
                let restored = plan.apply(tx)?;
                tx.set_detail(
                    AuditDetail::new()
                        .label("op", OP)
                        .count("restored", restored),
                );
                Ok(LlmDictionaryUndoUpgradeResult { restored })
            },
        )
        .map_err(|error| LlmError::from(error).into())
}
