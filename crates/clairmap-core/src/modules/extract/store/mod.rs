//! 抽取模块的存储：`ext_` 表的 SQL（ADR-0039 D94）。本模块私有（ARC-005），只放 SQL：
//! 不开事务、不提交、不做业务判断。
//!
//! 写入只在调用方已开启的写事务里进行（`Tx`）；读取用 `Query`，事务里的读取用 `Tx::query_view()`。
//! S 类表（提及、文档标签、项目词典）带五列元数据、删除用墓碑；L 类表（每份文档的抽取状态、用过的规则集）
//! 没有五列元数据。提及的原文与规范值是资料里的文本，只存在加密库里，不进日志、错误信息与审计（LOG-004）。
//!
//! - `mention`：提及（`ext_mention`）与文档标签（`ext_doc_tag`，规则的与 YARA 的）的写入和读取；
//! - `state`：每份文档的抽取状态（`ext_doc_state`）、用过的规则集（`ext_ruleset`）与状态查询；
//! - `rules`：导入的规则包（`ext_rule_pack`）与启停覆盖（`ext_rule_override`，全局库）；
//! - `dict`：词典（`ext_dictionary` 全局库、`ext_project_dict` 项目库）。
//!
//! 批量写入靠数据库层的语句缓存：每条语句是常量文本，`Tx::execute` 按文本取（或编译）预编译语句，
//! 一个写事务里成百上千次执行不重复编译。

mod dict;
mod mention;
pub(crate) use mention::changed_reading_model_sources;
pub(super) mod relaxed;
pub(super) use state::{
    reextract_counts, reextract_fingerprints_of, refresh_rule_revision, rule_states_page,
};
mod rules;
mod state;

#[cfg(test)]
pub(super) use self::dict::set_dict_source as set_dict_source_for_test;
#[allow(unused_imports, reason = "计数类型只在 store 内返回，调用方按字段读")]
pub(super) use self::dict::{
    DictRow as StoredDictRow, DictTable, ModelTermRemoval, dict_tombstone,
    dictionaries as stored_dicts, dictionary as stored_dict, discard_model_sources,
    discard_unknown_model_sources, legacy_dictionary_reset, legacy_dictionary_revision,
    legacy_dictionary_source_documents, legacy_model_publication_paths, legacy_model_publications,
    model_term_removals, model_term_statuses, retire_model_sources, unknown_model_term_count,
    unknown_model_terms_to_stop, upgrade_stop_notice_keys, upgrade_stopped_model_terms,
    upsert_dict, upsert_model_source, visit_dictionaries,
};
#[cfg(any(test, feature = "test-support"))]
pub(super) use self::mention::write_mentions;
#[allow(unused_imports, reason = "计数类型只在 store 内返回，调用方按字段读")]
pub(super) use self::mention::{
    MENTION_RAW_MAX_BYTES, MentionDelta, MentionDetailRows, PageQuery, RULE_HIT_LIMIT,
    StoredMention, TagDelta, YaraTag, active_for_document, children_of, column_score_rows,
    count_mentions_by_type, duplicate_model_hosts, flag_counts, independent_credential,
    mention_by_id, mention_detail_rows, mention_page, project_mention_counts,
    retire_duplicate_host, retire_mentions, retire_model_column, retire_tags,
    retired_model_headers_since, rule_hit_counts, rule_hit_rows, same_span_candidates,
    set_column_score, tag_counts, write_doc_tags, write_mention_partition, write_rule_mentions,
    write_yara_tags,
};
pub(super) use self::rules::{
    ImportedPackRow, imported_pack, imported_pack_count, imported_packs, overrides, pack_exists,
    set_pack_enabled, upsert_override, upsert_pack,
};
pub(super) use self::state::{
    Classification, DocState, classification_of, count_doc_states, count_stale_states,
    ensure_ruleset, extracted_documents, fingerprint_counts, fingerprints_of,
    global_rules_changed_since, oldest_extraction_outside, project_dicts_changed_since,
    retire_doc_state, state_of, upsert_classification, upsert_doc_state,
};
