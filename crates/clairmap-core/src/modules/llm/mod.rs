//! 语义分析：模型配置（OpenAI 兼容 / Anthropic 协议）、出机判定、结构化输出、落地校验、任务队列（LLM-*；ADR-0041；
//! 规范 docs/specs/llm.md）。
//!
//! 产品不内置推理引擎，只按两种协议连用户自己配置的模型服务（本机、自托管或在线）。模型是可选的：一个都没配时（0 档）
//! 所有非模型功能照常，模型任务跳过、不报错。
//!
//! # 子模块
//!
//! - `net`（私有）：网络层——URL 解析、去向分类与 DNS 解析、TLS、阻塞式 HTTP/1.1 客户端（不跟随重定向、不读代理环境变量、
//!   连接复核过的地址）。**网络相关的类型只出现在本模块里**（`cargo xtask arch` 的规则）；
//! - `gate`：出机闸门（LLM-002）；`client`：一次调用；`protocol`：两种协议的请求与流式响应；`schema`：本地 Schema 校验；
//!   `exchange`：问—答—校验；
//! - `template`：任务模板、数据边界标记与分块（LLM-003、LLM-005）；`ground`：落地校验（LLM-004）；
//! - `config`：模型配置（LLM-001）；`probe`：`llm test` 的探针与档位（LLM-006）；`hw`：硬件探测与推荐（LLM-008）；
//! - `route`：按档位路由（LLM-006）；`run`：任务队列、剩余时间、重跑比对（LLM-009、LLM-010、NTE-004 的模型一半）；
//! - `store`（私有）：全局库的 `llm_config` 与项目库的 `llm_queue`、`llm_job`、`llm_call`、`llm_candidate` 的 SQL。
//!
//! # 对外的窄接口
//!
//! 候选存在本模块的表里，其他模块只经 [`candidates_of_document`] 读。生产抽取任务完整结束时由 `extract` 发布软实体提及。
//! 本模块只经各模块的公开接口读文档、读规则命中计数、写提及（ARC-005）。

mod client;
pub(crate) mod config;
pub(crate) mod dispatch;
mod exchange;
mod gaps;
mod gate;
mod ground;
mod lifecycle;
#[allow(unused_imports, reason = "10b 将在资料退役事务中调用")]
pub(crate) use lifecycle::cancel_document;
pub(crate) use lifecycle::{
    LegacyAnalysisPath, LegacyDictionaryJob, legacy_dictionary_analysis,
    legacy_dictionary_body_candidates, legacy_dictionary_jobs,
};
pub(crate) mod hw;
mod net;
pub(crate) mod probe;
mod protocol;
pub(crate) mod qa;
#[cfg(test)]
mod receipt_tests;
mod route;
pub(crate) mod run;
mod schema;
mod store;
mod template;
pub(crate) mod template_mapping;
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod test_http;
#[cfg(test)]
mod tests;

use clairmap_contracts::llm_cmd::LlmCandidate;

use crate::infra::db::{Migration, ModuleMigrations, Query, SqlError, TableClass, TableSpec};

/// D122 尚无生产准入证据。关时不扫描，也不向模型发送任何放宽样例。
pub(crate) const RELAXATION_ADMITTED: bool = false;
pub(crate) const HIT_JUDGE_TEMPLATE_REVISION: u32 = 3;
pub(crate) const HIT_JUDGE_CONTEXT_BYTES: usize = 60;
pub(crate) const HIT_JUDGE_LABEL_CHARS: usize = 40;

/// 判断一处命中时能看到的块文本，换行已展平成空格。装的是原文，不实现 `Debug`。发给模型的上下文和判断缓存的指纹都从这里取。
#[derive(PartialEq, Eq)]
pub(crate) struct JudgeWindow {
    pub(crate) before: String,
    pub(crate) after: String,
    /// 还有更多文字，因字节上限没有取。只看本行时，到行首、行尾为止的不算。
    pub(crate) cut_before: bool,
    pub(crate) cut_after: bool,
}

/// 判断时用的列名：表格第 0 行里这一格的文字，去掉首尾空白，至多 [`HIT_JUDGE_LABEL_CHARS`] 字，多出的记作省略号。
/// 发给模型的和算指纹的都从这里取。
pub(crate) fn judge_label(text: &str) -> String {
    let text = text.trim();
    let mut label: String = text.chars().take(HIT_JUDGE_LABEL_CHARS).collect();
    if text.chars().nth(HIT_JUDGE_LABEL_CHARS).is_some() {
        label.push('…');
    }
    label
}

/// 原值前后各至多 [`HIT_JUDGE_CONTEXT_BYTES`] 字节，只在原值所在行内取。规则写了必需词，而本行取到的这一段与
/// `name`（键名、列名，只算送出去的那一截）里都没有的，不受行界限制：模型看不到标签会漏掉真口令。
/// 区间不合块文本时为空。原值跨行时，前文取起点所在行，后文取终点所在行。
pub(crate) fn judge_window(
    words: &clairmap_rules::engine::RequiredWords,
    rule: &str,
    text: &str,
    hit: std::ops::Range<usize>,
    name: &str,
) -> Option<JudgeWindow> {
    const BREAKS: [char; 2] = ['\n', '\r'];
    let value = text.get(hit.clone())?;
    let (mut head, mut tail) = (&text[..hit.start], &text[hit.end..]);
    // 原值自己以换行开头或结尾时，紧挨着的已经是相邻行。
    let line_head = if value.starts_with(BREAKS) {
        ""
    } else {
        &head[head.rfind(BREAKS).map_or(0, |at| at + 1)..]
    };
    let line_tail = if value.ends_with(BREAKS) {
        ""
    } else {
        &tail[..tail.find(BREAKS).unwrap_or(tail.len())]
    };
    // 前文从哪里起、后文到哪里止。
    let clip = |head: &str, tail: &str| {
        let mut from = head.len().saturating_sub(HIT_JUDGE_CONTEXT_BYTES);
        while !head.is_char_boundary(from) {
            from += 1;
        }
        let mut to = tail.len().min(HIT_JUDGE_CONTEXT_BYTES);
        while !tail.is_char_boundary(to) {
            to -= 1;
        }
        (from, to)
    };
    let (mut from, mut to) = clip(line_head, line_tail);
    let name = name
        .char_indices()
        .nth(HIT_JUDGE_LABEL_CHARS)
        .map_or(name, |(at, _)| &name[..at]);
    if words.lacks(rule, &[&line_head[from..], &line_tail[..to], name]) {
        (from, to) = clip(head, tail);
    } else {
        (head, tail) = (line_head, line_tail);
    }
    Some(JudgeWindow {
        before: head[from..].replace(BREAKS, " "),
        after: tail[..to].replace(BREAKS, " "),
        cut_before: from > 0,
        cut_after: to < tail.len(),
    })
}

/// 不指定配置时，有没有能做命中判断的模型。和 `llm run` 用同一个选法。
pub(crate) fn hit_judge_ready(global: &Query<'_>) -> Result<bool, SqlError> {
    use clairmap_contracts::llm_cmd::LlmTask;
    let configs = store::global::list(global)?;
    Ok(route::choose_for_scope(&configs, LlmTask::HitJudge, None, None, false).is_ok())
}

/// 从状态查询已经固定的全局快照选放宽级别，与发起抽取时用同样的路由。
pub(crate) fn read_relaxation_level(
    global: &Query<'_>,
) -> Result<clairmap_contracts::rulepack::RelaxLevel, SqlError> {
    use clairmap_contracts::llm_cmd::LlmTask;
    let configs = store::global::list(global)?;
    let policy = RELAXATION_ADMITTED
        .then(|| route::choose_for_scope(&configs, LlmTask::HitJudge, None, None, false).ok())
        .flatten()
        .and_then(|config| route::relaxation(config.tier, config.resource_level));
    Ok(policy.map(|(level, _)| level).unwrap_or_default())
}

/// 命中判断试过多轮仍答不出的资料，见 [`gaps::unanswered`]。
pub(crate) fn unanswered_documents(
    view: &Query<'_>,
    global: &Query<'_>,
) -> Result<std::collections::HashSet<String>, SqlError> {
    gaps::unanswered(view, &store::global::list(global)?)
}

pub(crate) fn judgement_revisions(
    view: &crate::infra::db::Query<'_>,
) -> Result<Vec<String>, crate::infra::db::SqlError> {
    use clairmap_contracts::llm_cmd::LlmKind;
    Ok(store::global::list(view)?
        .into_iter()
        .filter(|cfg| cfg.kind != LlmKind::Online)
        .map(|cfg| {
            crate::modules::extract::judgement_model_revision(&cfg.config_id, cfg.tested_hlc)
        })
        .collect())
}

/// 模型配置与共享调度状态都只保留在全局库。只有配置表持有 API Key。
const GLOBAL_TABLES: &[TableSpec] = &[
    TableSpec::table("llm_config", TableClass::L),
    TableSpec::table("llm_dispatch", TableClass::L),
];

/// 全局库里的语义分析模块迁移（模块键 `llm`）。
pub(crate) static GLOBAL_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "llm",
    tables: GLOBAL_TABLES,
    steps: &[
        Migration {
            version: 1,
            name: "config",
            sql: include_str!("migrations/global_0001_config.sql"),
        },
        Migration {
            version: 2,
            name: "adaptation",
            sql: include_str!("migrations/global_0002_adaptation.sql"),
        },
        Migration {
            version: 3,
            name: "dispatch",
            sql: include_str!("migrations/global_0003_dispatch.sql"),
        },
    ],
};

/// 项目库里本模块的表：队列、任务与调用记录是本机的执行状态（L 类）；候选是派生数据（D 类，可由重跑再生）。
const PROJECT_TABLES: &[TableSpec] = &[
    TableSpec::table("llm_queue", TableClass::L),
    TableSpec::table("llm_job", TableClass::L),
    TableSpec::table("llm_call", TableClass::L),
    TableSpec::table("llm_candidate", TableClass::D),
    TableSpec::table("llm_header_template", TableClass::S),
];

/// 项目库里的语义分析模块迁移（模块键 `llm`）。
pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "llm",
    tables: PROJECT_TABLES,
    steps: &[
        Migration {
            version: 1,
            name: "llm",
            sql: include_str!("migrations/project_0001_llm.sql"),
        },
        Migration {
            version: 2,
            name: "value",
            sql: include_str!("migrations/project_0002_value.sql"),
        },
        Migration {
            version: 3,
            name: "header_template",
            sql: include_str!("migrations/project_0003_header_template.sql"),
        },
    ],
};

/// 一个文档的候选（窄接口）：每个任务只取最近一个完成（或判好一部分）的任务的候选，含被落地校验拒绝的（`state = rejected`，带原因）。
#[allow(
    dead_code,
    reason = "提及层接入候选在 M2 后续的包；现在只有命令与测试使用"
)]
pub(crate) fn candidates_of_document(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Vec<LlmCandidate>, SqlError> {
    let Some(input) = lifecycle::Input::current(view, document_id)? else {
        return Ok(Vec::new());
    };
    let mut candidates = Vec::new();
    let mut tasks = clairmap_contracts::llm_cmd::LlmTask::ALL.to_vec();
    tasks.sort_by_key(|task| task.as_str());
    for task in tasks {
        let Some(job) = store::project::latest_job_for(view, document_id, task, None, true)? else {
            continue;
        };
        let mut jobs = vec![job];
        // 命中判断分几次补齐的，前几次判好的也还有效。
        if task == clairmap_contracts::llm_cmd::LlmTask::HitJudge {
            jobs.extend(store::project::partial_jobs_before(view, &jobs[0])?);
        }
        let mut seen = std::collections::HashSet::new();
        for job in jobs {
            if !lifecycle::readable(view, &job, &input)? {
                break;
            }
            candidates.extend(
                store::project::candidates_of_job(view, &job.job_id)?
                    .into_iter()
                    .map(run::candidate_view)
                    .filter(|c| {
                        c.mention_id
                            .as_ref()
                            .is_none_or(|id| seen.insert(id.clone()))
                    }),
            );
        }
    }
    Ok(candidates)
}
