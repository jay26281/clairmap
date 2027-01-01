//! 规则匹配与抽取：读 IR、匹配、提及与文档标签落库、任务与审计（EXT-*；ADR-0039 D93、D94）。
//!
//! 匹配本身在纯函数 crate `clairmap-rules` 里（不做 I/O、不起进程、不碰数据库与密钥，D91）；本模块负责：
//!
//! - 任务：`parse::commit_staged` 在 IR 写入成功的同一个写事务里经 `infra::jobs::enqueue_next` 排 `extract` 任务；
//!   本模块的运行循环只认领 `extract`（与 `classify`），抽取是核心里的 CPU 计算，不起 worker；
//! - 每份文档：只读事务里取当前解析代次与块（按 `seq` 分页，`parse::ir_blocks_after`），交给规则引擎匹配，
//!   写事务里先核对“该文档的当前解析代次仍是读到的那一代”与任务仍归本次运行，再写提及并结束尝试；
//! - 提及（`ext_mention`，S 类）：ID 所含字段与 `raw` 写入后不改；规则、包版本、置信度、属性、保留标记、`normalized`
//!   随重抽取更新；不再出现的打墓碑，之后又出现则复活；
//! - 文档标签（`ext_doc_tag`，S 类）、每份文档的抽取与分类状态（`ext_doc_state`，L 类）、用过的规则集（`ext_ruleset`，L 类）；
//! - 项目级词典（`ext_project_dict`，S 类）；全局库里的导入规则包、启停与全局词典（`ext_rule_pack`、`ext_rule_override`、
//!   `ext_dictionary`，R 类）。
//!
//! # 表
//!
//! | 表 | 库 | 类别 | 内容 |
//! |---|---|---|---|
//! | `ext_mention` | 项目 | S | 提及：块、区间、类型、原文、规范值、规则、置信度、属性、保留标记、父提及 |
//! | `ext_doc_tag` | 项目 | S | 文档级分类标签（来源 `rule` 或 `yara`） |
//! | `ext_doc_state` | 项目 | L | 每份文档最近一次抽取与分类的代次、规则集指纹、计数、是否截断 |
//! | `ext_ruleset` | 项目 | L | 用过的规则集指纹及其组成 |
//! | `ext_project_dict` | 项目 | S | 项目级词典 |
//! | `ext_rule_pack` | 全局 | R | 导入的规则包（TOML 原文） |
//! | `ext_rule_override` | 全局 | R | 内置或导入的整包 / 单条规则的启停 |
//! | `ext_dictionary` | 全局 | R | 全局词典 |
//!
//! 列的含义见 `migrations/0001_ext.sql` 与 `migrations/0001_ext_global.sql`。
//!
//! # 子模块与归属（切片 8 的接口冻结，s8-step0）
//!
//! - `run`（s8-a1）：[`run_extract`]——抽取长操作的执行器；
//! - `backend`（s8-a1）：匹配后端接缝（`MatchBackend` / `DocMatch`）与包着 `clairmap-rules` 的生产实现；
//! - `ruleset`（s8-a1；8b 起词典与注册表的装配归 s8-b2）：[`active_ruleset`]——内置 + 导入 + 停用 + 签名验证；
//! - `status`（s8-a1）：[`status`]、[`document_extraction`]、[`mention_page`]、[`mention_detail`]；
//! - `classify`（s8-b4）：YARA 分类任务的入队与消费（[`after_extract`]、[`drain`]）；
//! - `dict`（s8-b2）：词典的导入、删除与列出；
//! - `store`（私有，s8-a1）：`ext_` 表的 SQL。
//!
//! 状态：管线、存储、规则集装配、状态查询与审计（s8-a1）、命令（s8-a4）、两级词典与 `dict` 命令（s8-b2）已实现；
//! 分类由 s8-b4 填。
//! 业务模块（ARC-005）：任务表只经 `infra::jobs` 访问；跨模块只调用对方的公开接口（读 IR 用 `modules::parse` 的抽取读接口）。
//! 审计（LOG-003、LOG-004）：`extract` 长操作的 done 事件只有计数与枚举，不含任何匹配到的值、样例文本或文档内容。

mod admin;
pub(crate) mod arbitration;
mod backend;
mod classify;
mod column;
mod commit;
mod derived_keys;
mod dict;
mod graph_read;
mod hit;
mod judgement;
#[cfg(test)]
mod keep_terms_tests;
mod projection;
mod reading_evidence;
mod relaxed;
mod retirement;
mod rule_summary;
mod rule_version;
mod ruleset;
mod run;
mod source;
mod status;
mod store;
#[cfg(test)]
pub(crate) use self::status::status_full_assembly;

#[cfg(test)]
pub(crate) use self::admin::set_pack_source_for_test;
#[cfg(any(test, feature = "test-support"))]
pub(crate) use self::admin::{ProbeMention, probe_mentions};
pub(crate) use self::admin::{
    RuleAdminError, check_pack, check_trial_output, import_pack, list as rule_list,
    prepare_document_trial, show as rule_show, test_document as rule_test_document,
    test_samples as rule_test_samples, test_text as rule_test_text, toggle as rule_toggle,
};
pub(crate) use self::commit::{
    ExtractCommit, FactCommit, FactCoverage, FactProducer, ProducerRevision,
};
#[allow(unused_imports, reason = "资料生命周期编排接入时分发")]
pub(crate) use self::commit::{FactChange, FactChangeHook, publication_hook};
pub(crate) use self::commit::{mention_current_in_generation, model_ran};
#[cfg(any(test, feature = "test-support"))]
pub(crate) use self::dict::collect_model_dictionary as collect_model_dictionary_fixture;
#[cfg(test)]
pub(crate) use self::dict::set_dict_source_for_test;
pub(crate) use self::dict::{
    DictAdminError, MODEL_DICTIONARY_BROKEN, MODEL_DICTIONARY_SOURCE_VERSION,
    MODEL_DICTIONARY_STOP_LIMIT, ModelDictionaryDeletion, check_model_dictionary,
    has_model_dictionary, import_dict, list as dict_list, model_dictionary_list,
    model_dictionary_revoked, model_dictionary_unknown_sources, model_dictionary_upgrade_notice,
    model_dictionary_upgrade_receipt, plan_model_dictionary_deletion,
    plan_model_dictionary_upgrade_undo, remove_dict, resume_model_dictionary,
    revoke_model_dictionary, unknown_model_revoke_plan,
};
#[cfg(test)]
pub(crate) use self::graph_read::set_risk_mention_fixture;
pub(crate) use self::graph_read::{
    EvidenceLocation, EvidenceMention, GraphInput, GraphMention, block_mentions,
    complete_graph_input, complete_rule_input as complete_rule_snapshot, document_has_mentions,
    evidence_at_block, evidence_location, evidence_mentions, graph_input, graph_mention,
    graph_mention_budget_exceeded, graph_mentions, has_mentions, near_hosts, risk_account_mentions,
    rule_extractions_waiting, same_text_mentions,
};

#[allow(unused_imports, reason = "9b 消费派生结果；不提前注册图谱命令")]
pub(crate) use self::arbitration::{
    ArbitrationSnapshot, MAX_BLOCKS, MAX_MENTIONS, arbitrate_document, mention_blocks,
    mention_count, most_repeated_value, recorded_mentions,
};
#[cfg(test)]
pub(crate) use self::arbitration::{fail_commits_for_tests, set_recorded_mentions_for_tests};
#[allow(unused_imports, reason = "切片 8 的接口冻结；s8-a4 接入命令")]
pub(crate) use self::classify::{CompileCheck, SandboxEnv, after_extract, compile_check, drain};
#[allow(unused_imports, reason = "切片 8 的接口冻结；s8-a4 接入命令")]
pub(crate) use self::projection::document_spans;
pub(crate) use self::rule_version::{
    FingerprintUse, RuleProof, cached_fingerprint, extraction_proof, global_rule_revision,
    read as stored_rule_proof, rule_input_digest, verified as verified_rule_proof,
    verified_extraction,
};
#[cfg(test)]
pub(crate) use self::ruleset::assembly_count;
#[allow(unused_imports, reason = "切片 8：命令层接入入口")]
pub(crate) use self::ruleset::{
    ActiveRuleset, OFFICIAL_RULE_KEYS, RulesetOptions, SignatureState, active_ruleset,
    active_ruleset_with_options, dictionary_input, has_user_dictionaries, required_words,
};
#[allow(unused_imports, reason = "切片 8 的接口冻结；s8-a4 接入命令")]
pub(crate) use self::run::{
    ExtractProgress, ExtractRequest, ExtractRunError, ExtractScope, PreparedRules, run_extract,
    run_extract_committing, run_extract_configured, run_extract_with,
};
pub(in crate::modules) use self::status::MentionDetailPage;
#[allow(unused_imports, reason = "切片 8 的接口冻结；s8-a4 接入命令")]
pub(crate) use self::status::{
    MENTION_MASK, completed_extractions, count_pipeline_rules_changed, count_reextracting,
    document_extraction, fingerprint_counts, mention_cursor_is_valid, mention_detail, mention_page,
    mention_page_with_coverage, mention_show_output, outdated_judgement_list, reextract_hint,
    stale_reasons, status, status_configured,
};

pub(crate) use self::column::{
    ColumnHint, access_type as column_access_type, candidate_type as column_candidate_type,
    column_value_fits,
};
pub(crate) use self::hit::{rule_hit_counts, rule_hit_samples};
#[cfg(any(test, feature = "test-support"))]
pub(crate) use self::judgement::age_for_test as age_judgements_for_test;
pub(crate) use self::judgement::{
    apply_strict as apply_strict_judgements, cached_strict_ids as cached_strict_judgements,
    model_revision as judgement_model_revision, request_refresh as request_judgement_refresh,
    rule_task as judgement_rule_task, verified_rule_task as verified_judgement_rule_task,
};
#[cfg(test)]
pub(crate) use self::judgement::{
    corrupt_for_test as corrupt_judgements_for_test,
    settle_unfinished_for_test as settle_unfinished_judgements_for_test, truncate_for_test,
};
pub(crate) use self::reading_evidence::changed_reading_model_sources;
pub(crate) use self::relaxed::{
    RELAXED_LIMIT, RelaxGrouping, RelaxSnapshot, RelaxVerdict, apply as apply_relaxed_judgements,
    cache_applied as cache_relaxed_judgements, false_history as relaxed_false_history,
    list as list_relaxed, samples as relaxed_samples,
};
#[allow(unused_imports, reason = "资料生命周期编排接入时调用")]
pub(crate) use self::retirement::{
    RetirementCommit, RetirementCounts, RetirementScope, retire_document,
};
pub(crate) use self::source::{
    ColumnSource, ModelPartition, SourceMention, SourceReplacement, allows_model_mention,
    replace_source_mentions, retired_model_headers_since, revoke_model_column,
};

use crate::infra::db::{Migration, ModuleMigrations, TableClass, TableSpec};

/// 本模块在项目库里的表与类别（见 `migrations/0001_ext.sql` 的头注释）。
const PROJECT_TABLES: &[TableSpec] = &[
    TableSpec::table("ext_mention", TableClass::S),
    TableSpec::table("ext_doc_tag", TableClass::S),
    TableSpec::table("ext_doc_state", TableClass::L),
    TableSpec::table("ext_ruleset", TableClass::L),
    TableSpec::table("ext_project_dict", TableClass::S),
    TableSpec::table("ext_relaxed_candidate", TableClass::D),
    TableSpec::table("ext_model_dict_source", TableClass::S).initialize_at(
        dict::MODEL_DICTIONARY_SOURCE_VERSION,
        dict::backfill_model_dictionary_sources,
    ),
];

/// 本模块在全局库里的表与类别（见 `migrations/0001_ext_global.sql` 的头注释）。
const GLOBAL_TABLES: &[TableSpec] = &[
    TableSpec::table("ext_rule_pack", TableClass::R),
    TableSpec::table("ext_rule_override", TableClass::R),
    TableSpec::table("ext_dictionary", TableClass::R),
];

pub(crate) const MENTION_STATUS_COUNTS_MIGRATION_VERSION: u32 = 4;

/// 项目库里的抽取模块迁移（模块键 `ext`）。
pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "ext",
    tables: PROJECT_TABLES,
    steps: &[
        Migration {
            version: 1,
            name: "mentions",
            sql: include_str!("migrations/0001_ext.sql"),
        },
        Migration {
            version: 2,
            name: "relaxed",
            sql: include_str!("migrations/0002_relaxed.sql"),
        },
        Migration {
            version: dict::MODEL_DICTIONARY_SOURCE_VERSION,
            name: "model_dictionary_sources",
            sql: include_str!("migrations/0003_model_dictionary_sources.sql"),
        },
        Migration {
            version: MENTION_STATUS_COUNTS_MIGRATION_VERSION,
            name: "mention_status_counts",
            sql: include_str!("migrations/0004_mention_status_counts.sql"),
        },
    ],
};

/// 全局库里的抽取模块迁移（模块键 `ext`）。
pub(crate) static GLOBAL_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "ext",
    tables: GLOBAL_TABLES,
    steps: &[Migration {
        version: 1,
        name: "rules",
        sql: include_str!("migrations/0001_ext_global.sql"),
    }],
};

pub(crate) use source::retire_previous_model_source;

/// 供导航使用的活标签及其规则出处。
pub(crate) fn navigation_tags(
    view: &crate::infra::db::Query<'_>,
    doc: &str,
) -> Result<Vec<(String, String)>, crate::infra::db::SqlError> {
    if !crate::infra::db::has_migration(view, "ext", 1)? {
        return Ok(Vec::new());
    }
    view.query_all(
        "SELECT tag,source || ':' || rule || '@' || pack_version FROM ext_doc_tag
         WHERE document_id=?1 AND deleted=0 ORDER BY tag,source,rule,tag_id",
        &[doc.into()],
        |r| Ok((r.get_text(0)?, r.get_text(1)?)),
    )
}

/// 按当前解析代且仍生效的提及统计类型，只读类型与位置。
pub(crate) fn navigation_entities(
    view: &crate::infra::db::Query<'_>,
    doc: &str,
) -> Result<Vec<(clairmap_contracts::ontology::EntityType, u64)>, crate::infra::db::SqlError> {
    if !crate::infra::db::has_migration(view, "ext", 1)? {
        return Ok(Vec::new());
    }
    let Some(ir) = crate::modules::parse::extraction_ir(view, doc)? else {
        return Ok(Vec::new());
    };
    let mentions = view.query_all(
        "SELECT entity_type, block_id, mention_id FROM ext_mention WHERE document_id=?1 AND deleted=0 AND example=0",
        &[doc.into()], |r| Ok((r.get_text(0)?,r.get_text(1)?,r.get_text(2)?)),
    )?;
    if mentions.is_empty() {
        return Ok(Vec::new());
    }
    let blocks = crate::modules::parse::navigation_blocks(view, doc, ir.generation)?;
    let mut counts = std::collections::BTreeMap::new();
    let rejected = crate::modules::resolve::rejected_mentions(view, doc)?;
    for (kind, block, mention) in mentions {
        if !rejected.contains(&mention)
            && blocks.contains(&block)
            && let Some(kind) = crate::infra::db::parse_enum(&kind)
        {
            *counts.entry(kind).or_default() += 1;
        }
    }
    Ok(counts.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 迁移 SQL 里建的表与登记的表一一对应（登记漏了表，`lint_schema` 会报“表没有登记模块与类别”）。
    #[test]
    fn arc_005_migrations_declare_exactly_the_tables_they_create() {
        for (what, migrations, tables) in [
            ("项目库", &PROJECT_MIGRATIONS, PROJECT_TABLES),
            ("全局库", &GLOBAL_MIGRATIONS, GLOBAL_TABLES),
        ] {
            let sql = migrations
                .steps
                .iter()
                .map(|step| step.sql)
                .collect::<Vec<_>>()
                .join("\n");
            let created: Vec<&str> = sql
                .lines()
                .filter_map(|line| line.trim().strip_prefix("CREATE TABLE "))
                .map(|rest| rest.split_whitespace().next().expect("表名"))
                .collect();
            let registered: Vec<&str> = tables.iter().map(|spec| spec.name).collect();
            assert_eq!(created, registered, "{what}");
            // S / R 类表带齐五列元数据；L 类不带。
            for spec in tables {
                let has_meta = sql.contains(&format!("{} (", spec.name))
                    && [
                        "created_by",
                        "created_hlc",
                        "updated_by",
                        "updated_hlc",
                        "deleted",
                    ]
                    .iter()
                    .all(|column| {
                        let start = sql
                            .find(&format!("CREATE TABLE {} (", spec.name))
                            .expect("表");
                        let end = start + sql[start..].find(") STRICT").expect("表定义结束");
                        sql[start..end].contains(&format!("{column} "))
                    });
                assert_eq!(
                    has_meta,
                    spec.class.needs_meta_columns(),
                    "{} 的五列元数据",
                    spec.name
                );
            }
            assert_eq!(migrations.module, "ext");
            assert_eq!(migrations.steps[0].version, 1);
        }
    }
}
