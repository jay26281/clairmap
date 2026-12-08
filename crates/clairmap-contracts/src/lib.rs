//! 对外数据契约（ARC-006）。
//!
//! 本 crate 只定义数据结构，不做任何 I/O。所有对外交换的数据（worker 输出的 IR、插件协议、
//! 规则包、审计事件、CLI `--json` 输出、配置文件、密钥文件）都以这里的 Rust 类型为唯一来源，
//! 由 `cargo xtask schema` 生成 `schemas/` 下的 JSON Schema（2020-12）。
//!
//! 新增对外数据结构时：在对应模块定义类型，在 [`registry`] 中登记，再运行 `cargo xtask schema`。
//!
//! 携带明文内容的类型（IR 的块、提及、实体等）刻意不实现 `Debug`，
//! 防止被意外打印到日志或错误信息中（LOG-004）。

pub mod audit;
pub mod cli;
pub mod common;
pub mod config;
pub mod config_cmd;
pub mod dictionary;
pub mod extract_cmd;
pub mod ingest;
pub mod ir;
pub mod keystore;
pub mod llm_cmd;
pub mod log_cmd;
pub mod note;
pub mod ocr;
pub mod ontology;
pub mod parse_cmd;
pub mod password_cmd;
pub mod plugin;
pub mod project;
pub mod rule_cmd;
pub mod rulepack;
pub mod system;
pub mod worker;

use std::any::TypeId;

use schemars::JsonSchema;
use serde_json::Value;

/// 一个已登记的契约。
pub struct Contract {
    /// 契约名称，如 `ir.document`，用于 Schema 文件名与 `$id`。
    pub name: &'static str,
    /// 契约主版本号，不兼容的变更须递增。
    pub version: u32,
    type_id: TypeId,
    generate: fn() -> Value,
}

impl Contract {
    /// 生成该契约的 JSON Schema。
    pub fn schema(&self) -> Value {
        (self.generate)()
    }
}

fn contract<T: JsonSchema + 'static>(name: &'static str, version: u32) -> Contract {
    Contract {
        name,
        version,
        type_id: TypeId::of::<T>(),
        generate: schema_of::<T>,
    }
}

fn schema_of<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).expect("JSON Schema 可以序列化为 JSON")
}

/// 全部已登记的契约，按名称排序。
pub fn registry() -> Vec<Contract> {
    let mut contracts = vec![
        contract::<audit::AuditEvent>("log.audit-event", audit::AUDIT_EVENT_VERSION),
        contract::<cli::Envelope>("cli.envelope", cli::ENVELOPE_VERSION),
        contract::<cli::VersionInfo>("cli.version-info", cli::ENVELOPE_VERSION),
        contract::<system::ClientInfo>("cli.client-info", cli::ENVELOPE_VERSION),
        contract::<system::ClientInfoParams>("cli.client-info-params", cli::ENVELOPE_VERSION),
        contract::<system::DoctorParams>("cli.doctor-params", cli::ENVELOPE_VERSION),
        contract::<system::DoctorReport>("cli.doctor-report", cli::ENVELOPE_VERSION),
        contract::<system::HelpParams>("cli.help-params", cli::ENVELOPE_VERSION),
        contract::<system::HelpText>("cli.help-text", cli::ENVELOPE_VERSION),
        contract::<system::InitParams>("cli.init-params", cli::ENVELOPE_VERSION),
        contract::<system::InitReport>("cli.init-report", cli::ENVELOPE_VERSION),
        contract::<system::KeyPathInfo>("cli.key-path-info", cli::ENVELOPE_VERSION),
        contract::<system::KeyPathParams>("cli.key-path-params", cli::ENVELOPE_VERSION),
        contract::<system::KeyExportParams>("cli.key-export-params", cli::ENVELOPE_VERSION),
        contract::<system::KeyExportResult>("cli.key-export-result", cli::ENVELOPE_VERSION),
        contract::<system::KeyImportParams>("cli.key-import-params", cli::ENVELOPE_VERSION),
        contract::<system::KeyImportResult>("cli.key-import-result", cli::ENVELOPE_VERSION),
        contract::<keystore::KeyImportPending>(
            "keystore.key-import-pending",
            keystore::KEY_IMPORT_PENDING_VERSION,
        ),
        contract::<system::VersionParams>("cli.version-params", cli::ENVELOPE_VERSION),
        contract::<project::DestroyedProject>("cli.destroyed-project", cli::ENVELOPE_VERSION),
        contract::<project::ProjectCreateParams>(
            "cli.project-create-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<project::ProjectDeleteParams>(
            "cli.project-delete-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<project::ProjectDetail>("cli.project-detail", cli::ENVELOPE_VERSION),
        contract::<project::ProjectList>("cli.project-list", cli::ENVELOPE_VERSION),
        contract::<project::ProjectListParams>("cli.project-list-params", cli::ENVELOPE_VERSION),
        contract::<project::ProjectSetParams>("cli.project-set-params", cli::ENVELOPE_VERSION),
        contract::<project::ProjectSetResult>("cli.project-set-result", cli::ENVELOPE_VERSION),
        contract::<project::ProjectStateResult>("cli.project-state-result", cli::ENVELOPE_VERSION),
        contract::<project::ProjectTargetParams>(
            "cli.project-target-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<project::ProjectUseParams>("cli.project-use-params", cli::ENVELOPE_VERSION),
        contract::<project::ProjectUseResult>("cli.project-use-result", cli::ENVELOPE_VERSION),
        contract::<config::Config>("config", config::CONFIG_VERSION),
        contract::<config_cmd::ConfigChangeResult>(
            "cli.config-change-result",
            cli::ENVELOPE_VERSION,
        ),
        contract::<config_cmd::ConfigEntry>("cli.config-entry", cli::ENVELOPE_VERSION),
        contract::<config_cmd::ConfigGetParams>("cli.config-get-params", cli::ENVELOPE_VERSION),
        contract::<config_cmd::ConfigList>("cli.config-list", cli::ENVELOPE_VERSION),
        contract::<config_cmd::ConfigListParams>("cli.config-list-params", cli::ENVELOPE_VERSION),
        contract::<config_cmd::ConfigSetParams>("cli.config-set-params", cli::ENVELOPE_VERSION),
        contract::<config_cmd::ConfigUnsetParams>("cli.config-unset-params", cli::ENVELOPE_VERSION),
        contract::<config_cmd::ProjectConfigChangeResult>(
            "cli.project-config-change-result",
            cli::ENVELOPE_VERSION,
        ),
        contract::<config_cmd::ProjectConfigSetParams>(
            "cli.project-config-set-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<config_cmd::ProjectConfigUnsetParams>(
            "cli.project-config-unset-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<ingest::BatchList>("cli.batch-list", cli::ENVELOPE_VERSION),
        contract::<ingest::BatchListParams>("cli.batch-list-params", cli::ENVELOPE_VERSION),
        contract::<ingest::BatchShowParams>("cli.batch-show-params", cli::ENVELOPE_VERSION),
        contract::<ingest::DocListParams>("cli.doc-list-params", cli::ENVELOPE_VERSION),
        contract::<ingest::DocProvenanceParams>("cli.doc-provenance-params", cli::ENVELOPE_VERSION),
        contract::<extract_cmd::ExtractRunParams>("cli.extract-run-params", cli::ENVELOPE_VERSION),
        contract::<extract_cmd::ExtractSummary>("cli.extract-run", cli::ENVELOPE_VERSION),
        contract::<extract_cmd::ExtractStatusParams>(
            "cli.extract-status-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<extract_cmd::ExtractStatus>("cli.extract-status", cli::ENVELOPE_VERSION),
        contract::<extract_cmd::MentionListParams>(
            "cli.mention-list-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<extract_cmd::MentionList>("cli.mention-list", cli::ENVELOPE_VERSION),
        contract::<extract_cmd::MentionShowParams>(
            "cli.mention-show-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<extract_cmd::MentionDetail>("cli.mention-show", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleListParams>("cli.rule-list-params", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleList>("cli.rule-list", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleShowParams>("cli.rule-show-params", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleDetail>("cli.rule-show", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleTestParams>("cli.rule-test-params", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleTestResult>("cli.rule-test", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleCheckParams>("cli.rule-check-params", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleCheckReport>("cli.rule-check", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleImportParams>("cli.rule-import-params", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleImportResult>("cli.rule-import", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleToggleParams>("cli.rule-toggle-params", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::RuleToggleResult>("cli.rule-toggle", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::DictListParams>("cli.dict-list-params", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::DictList>("cli.dict-list", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::DictImportParams>("cli.dict-import-params", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::DictImportResult>("cli.dict-import", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::DictRemoveParams>("cli.dict-remove-params", cli::ENVELOPE_VERSION),
        contract::<rule_cmd::DictRemoveResult>("cli.dict-remove", cli::ENVELOPE_VERSION),
        contract::<ingest::DocShowParams>("cli.doc-show-params", cli::ENVELOPE_VERSION),
        contract::<ingest::DocumentDetail>("cli.doc-detail", cli::ENVELOPE_VERSION),
        contract::<ingest::DocumentList>("cli.doc-list", cli::ENVELOPE_VERSION),
        contract::<ingest::DocumentProvenance>("cli.doc-provenance", cli::ENVELOPE_VERSION),
        contract::<ingest::ImportParams>("cli.import-params", cli::ENVELOPE_VERSION),
        contract::<ingest::ImportReport>("cli.import-report", cli::ENVELOPE_VERSION),
        contract::<ir::Document>("ir.document", ir::IR_VERSION),
        contract::<keystore::ClientRecord>("keystore.client-record", keystore::KEY_FILE_VERSION),
        contract::<keystore::KeyFile>("keystore.key-file", keystore::KEY_FILE_VERSION),
        contract::<keystore::ProjectKeyFile>("keystore.project-key", keystore::KEY_FILE_VERSION),
        contract::<note::NoteAddParams>("cli.note-add-params", cli::ENVELOPE_VERSION),
        contract::<note::NoteAddResult>("cli.note-add-result", cli::ENVELOPE_VERSION),
        contract::<parse_cmd::ParseRunParams>("cli.parse-run-params", cli::ENVELOPE_VERSION),
        contract::<parse_cmd::ParseSummary>("cli.parse-run", cli::ENVELOPE_VERSION),
        contract::<parse_cmd::ParseStatusParams>("cli.parse-status-params", cli::ENVELOPE_VERSION),
        contract::<parse_cmd::ParseStatus>("cli.parse-status", cli::ENVELOPE_VERSION),
        contract::<parse_cmd::DocReparseParams>("cli.doc-reparse-params", cli::ENVELOPE_VERSION),
        contract::<parse_cmd::ParseClearCacheParams>(
            "cli.parse-clear-cache-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<parse_cmd::ParseCacheCleared>(
            "cli.parse-clear-cache-result",
            cli::ENVELOPE_VERSION,
        ),
        contract::<password_cmd::PasswordAddParams>(
            "cli.password-add-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<password_cmd::PasswordAddResult>(
            "cli.password-add-result",
            cli::ENVELOPE_VERSION,
        ),
        contract::<password_cmd::PasswordListParams>(
            "cli.password-list-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<password_cmd::PasswordList>("cli.password-list", cli::ENVELOPE_VERSION),
        contract::<password_cmd::PasswordRemoveParams>(
            "cli.password-remove-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<password_cmd::PasswordRemoveResult>(
            "cli.password-remove-result",
            cli::ENVELOPE_VERSION,
        ),
        contract::<llm_cmd::LlmConfigAddParams>("cli.llm-config-add-params", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmConfigAddResult>("cli.llm-config-add-result", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmConfigTargetParams>(
            "cli.llm-config-target-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<llm_cmd::LlmConfigListParams>(
            "cli.llm-config-list-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<llm_cmd::LlmConfigList>("cli.llm-config-list", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmConfigDetail>("cli.llm-config-detail", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmConfigChangeResult>(
            "cli.llm-config-change-result",
            cli::ENVELOPE_VERSION,
        ),
        contract::<llm_cmd::LlmTestParams>("cli.llm-test-params", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmTestReport>("cli.llm-test-report", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmHwParams>("cli.llm-hw-params", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmHardware>("cli.llm-hardware", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmRunParams>("cli.llm-run-params", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmRunReport>("cli.llm-run-report", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmQueueParams>("cli.llm-queue-params", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmQueueControlParams>(
            "cli.llm-queue-control-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<llm_cmd::LlmQueueCancelParams>(
            "cli.llm-queue-cancel-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<llm_cmd::LlmQueueReport>("cli.llm-queue-report", cli::ENVELOPE_VERSION),
        contract::<llm_cmd::LlmCandidatesParams>(
            "cli.llm-candidates-params",
            cli::ENVELOPE_VERSION,
        ),
        contract::<llm_cmd::LlmCandidateList>("cli.llm-candidate-list", cli::ENVELOPE_VERSION),
        contract::<ontology::DecisionOp>("ontology.decision-op", ontology::ONTOLOGY_VERSION),
        contract::<ontology::Entity>("ontology.entity", ontology::ONTOLOGY_VERSION),
        contract::<ontology::Mention>("ontology.mention", ontology::ONTOLOGY_VERSION),
        contract::<ontology::Relation>("ontology.relation", ontology::ONTOLOGY_VERSION),
        contract::<plugin::InitializeParams>(
            "plugin.initialize-params",
            plugin::PLUGIN_API_VERSION,
        ),
        contract::<plugin::PluginManifest>("plugin.manifest", plugin::PLUGIN_API_VERSION),
        contract::<plugin::ProcessParams>("plugin.process-params", plugin::PLUGIN_API_VERSION),
        contract::<plugin::ProcessResult>("plugin.process-result", plugin::PLUGIN_API_VERSION),
        contract::<rulepack::RulePack>("rules.pack", rulepack::RULE_PACK_VERSION),
        contract::<dictionary::Dictionary>("rules.dictionary", dictionary::DICTIONARY_VERSION),
        contract::<dictionary::PlatformRegistry>(
            "rules.platform-registry",
            dictionary::PLATFORM_REGISTRY_VERSION,
        ),
        contract::<dictionary::Vocabulary>("rules.vocabulary", dictionary::VOCABULARY_VERSION),
        contract::<log_cmd::LogQueryParams>("cli.log-query-params", cli::ENVELOPE_VERSION),
        contract::<log_cmd::LogQueryResult>("cli.log-query-result", cli::ENVELOPE_VERSION),
        contract::<log_cmd::LogVerifyParams>("cli.log-verify-params", cli::ENVELOPE_VERSION),
        contract::<log_cmd::LogVerifyReport>("cli.log-verify-report", cli::ENVELOPE_VERSION),
        contract::<worker::Hello>("worker.hello", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::Task>("worker.task", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::ReadRequest>("worker.read", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::ChildHeader>("worker.child", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::IrHead>("worker.ir-head", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::IrBlocks>("worker.ir-blocks", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::IrRefs>("worker.ir-refs", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::Done>("worker.done", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::Probe>("worker.probe", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::ProbeResult>("worker.probe-result", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::OcrPlan>("worker.ocr-plan", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::OcrCacheReply>("worker.ocr-cache", worker::WORKER_PROTOCOL_VERSION),
        contract::<worker::Classified>("worker.classified", worker::WORKER_PROTOCOL_VERSION),
    ];
    contracts.sort_by_key(|contract| contract.name);
    contracts
}

/// 按名称查找已登记的契约。
pub fn find_contract(name: &str) -> Option<Contract> {
    registry()
        .into_iter()
        .find(|contract| contract.name == name)
}

/// 按 Rust 类型查找它登记的契约名称；类型没有登记时返回 `None`。
///
/// 命令注册表（ARC-007）用它从参数类型与输出类型得到 Schema 的登记名，
/// 一致性测试据此保证每个命令的类型都已登记。
pub fn contract_name_of<T: 'static>() -> Option<&'static str> {
    let wanted = TypeId::of::<T>();
    registry()
        .into_iter()
        .find(|contract| contract.type_id == wanted)
        .map(|contract| contract.name)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::registry;

    #[test]
    fn arc_006_registry_is_unique_and_uses_draft_2020_12() {
        let mut names = BTreeSet::new();
        for contract in registry() {
            assert!(
                names.insert(contract.name),
                "契约重复登记：{}",
                contract.name
            );
            assert!(
                contract.version >= 1,
                "{} 的主版本号应从 1 开始",
                contract.name
            );
            let schema = contract.schema();
            assert_eq!(
                schema["$schema"], "https://json-schema.org/draft/2020-12/schema",
                "{} 应使用 JSON Schema 2020-12",
                contract.name
            );
        }
        assert_eq!(names.len(), 146);
    }

    // REQ: SBX-006
    #[test]
    fn arc_006_worker_protocol_contracts_are_registered_by_type() {
        use super::worker;
        let expected = [
            (super::contract_name_of::<worker::Hello>(), "worker.hello"),
            (super::contract_name_of::<worker::Task>(), "worker.task"),
            (
                super::contract_name_of::<worker::ReadRequest>(),
                "worker.read",
            ),
            (
                super::contract_name_of::<worker::ChildHeader>(),
                "worker.child",
            ),
            (
                super::contract_name_of::<worker::IrHead>(),
                "worker.ir-head",
            ),
            (
                super::contract_name_of::<worker::IrBlocks>(),
                "worker.ir-blocks",
            ),
            (
                super::contract_name_of::<worker::IrRefs>(),
                "worker.ir-refs",
            ),
            (super::contract_name_of::<worker::Done>(), "worker.done"),
            (super::contract_name_of::<worker::Probe>(), "worker.probe"),
            (
                super::contract_name_of::<worker::ProbeResult>(),
                "worker.probe-result",
            ),
            (
                super::contract_name_of::<worker::OcrPlan>(),
                "worker.ocr-plan",
            ),
            (
                super::contract_name_of::<worker::OcrCacheReply>(),
                "worker.ocr-cache",
            ),
            (
                super::contract_name_of::<worker::Classified>(),
                "worker.classified",
            ),
        ];
        for (found, name) in expected {
            assert_eq!(found, Some(name));
            let schema = super::find_contract(name).expect("已登记").schema();
            assert_eq!(schema["additionalProperties"], false, "{name} 拒绝未知字段");
        }
        // 嵌套的帧结构不单独登记。
        assert_eq!(super::contract_name_of::<worker::TaskLimits>(), None);
        assert_eq!(
            registry()
                .iter()
                .filter(|contract| contract.name.starts_with("worker."))
                .count(),
            13
        );
    }

    #[test]
    fn arc_006_import_and_note_contracts_are_registered_by_type() {
        // 命令注册表（ARC-007）靠 `contract_name_of` 从类型找到登记名；名称一经发布不改。
        assert_eq!(
            super::contract_name_of::<super::ingest::ImportParams>(),
            Some("cli.import-params")
        );
        assert_eq!(
            super::contract_name_of::<super::ingest::ImportReport>(),
            Some("cli.import-report")
        );
        assert_eq!(
            super::contract_name_of::<super::ingest::BatchListParams>(),
            Some("cli.batch-list-params")
        );
        assert_eq!(
            super::contract_name_of::<super::ingest::BatchList>(),
            Some("cli.batch-list")
        );
        assert_eq!(
            super::contract_name_of::<super::ingest::BatchShowParams>(),
            Some("cli.batch-show-params")
        );
        assert_eq!(
            super::contract_name_of::<super::ingest::DocListParams>(),
            Some("cli.doc-list-params")
        );
        assert_eq!(
            super::contract_name_of::<super::ingest::DocumentList>(),
            Some("cli.doc-list")
        );
        assert_eq!(
            super::contract_name_of::<super::ingest::DocShowParams>(),
            Some("cli.doc-show-params")
        );
        assert_eq!(
            super::contract_name_of::<super::ingest::DocumentDetail>(),
            Some("cli.doc-detail")
        );
        assert_eq!(
            super::contract_name_of::<super::ingest::DocProvenanceParams>(),
            Some("cli.doc-provenance-params")
        );
        assert_eq!(
            super::contract_name_of::<super::ingest::DocumentProvenance>(),
            Some("cli.doc-provenance")
        );
        assert_eq!(
            super::contract_name_of::<super::note::NoteAddParams>(),
            Some("cli.note-add-params")
        );
        assert_eq!(
            super::contract_name_of::<super::note::NoteAddResult>(),
            Some("cli.note-add-result")
        );
        // 共享的嵌套类型不单独登记：它们只出现在上面这些契约的 `$defs` 里。
        assert_eq!(super::contract_name_of::<super::ingest::BatchInfo>(), None);
    }

    #[test]
    fn arc_006_slice_8_contracts_are_registered_by_type() {
        // 切片 8 的命令类型与规则数据格式（ADR-0039）都按类型登记；名称一经发布不改。
        use super::{dictionary, extract_cmd, rule_cmd};
        let expected: [(Option<&'static str>, &'static str); 30] = [
            (
                super::contract_name_of::<dictionary::Dictionary>(),
                "rules.dictionary",
            ),
            (
                super::contract_name_of::<dictionary::PlatformRegistry>(),
                "rules.platform-registry",
            ),
            (
                super::contract_name_of::<dictionary::Vocabulary>(),
                "rules.vocabulary",
            ),
            (
                super::contract_name_of::<extract_cmd::ExtractRunParams>(),
                "cli.extract-run-params",
            ),
            (
                super::contract_name_of::<extract_cmd::ExtractSummary>(),
                "cli.extract-run",
            ),
            (
                super::contract_name_of::<extract_cmd::ExtractStatusParams>(),
                "cli.extract-status-params",
            ),
            (
                super::contract_name_of::<extract_cmd::ExtractStatus>(),
                "cli.extract-status",
            ),
            (
                super::contract_name_of::<extract_cmd::MentionListParams>(),
                "cli.mention-list-params",
            ),
            (
                super::contract_name_of::<extract_cmd::MentionList>(),
                "cli.mention-list",
            ),
            (
                super::contract_name_of::<extract_cmd::MentionShowParams>(),
                "cli.mention-show-params",
            ),
            (
                super::contract_name_of::<extract_cmd::MentionDetail>(),
                "cli.mention-show",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleListParams>(),
                "cli.rule-list-params",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleList>(),
                "cli.rule-list",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleShowParams>(),
                "cli.rule-show-params",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleDetail>(),
                "cli.rule-show",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleTestParams>(),
                "cli.rule-test-params",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleTestResult>(),
                "cli.rule-test",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleCheckParams>(),
                "cli.rule-check-params",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleCheckReport>(),
                "cli.rule-check",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleImportParams>(),
                "cli.rule-import-params",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleImportResult>(),
                "cli.rule-import",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleToggleParams>(),
                "cli.rule-toggle-params",
            ),
            (
                super::contract_name_of::<rule_cmd::RuleToggleResult>(),
                "cli.rule-toggle",
            ),
            (
                super::contract_name_of::<rule_cmd::DictListParams>(),
                "cli.dict-list-params",
            ),
            (
                super::contract_name_of::<rule_cmd::DictList>(),
                "cli.dict-list",
            ),
            (
                super::contract_name_of::<rule_cmd::DictImportParams>(),
                "cli.dict-import-params",
            ),
            (
                super::contract_name_of::<rule_cmd::DictImportResult>(),
                "cli.dict-import",
            ),
            (
                super::contract_name_of::<rule_cmd::DictRemoveParams>(),
                "cli.dict-remove-params",
            ),
            (
                super::contract_name_of::<rule_cmd::DictRemoveResult>(),
                "cli.dict-remove",
            ),
            (
                super::contract_name_of::<super::worker::Classified>(),
                "worker.classified",
            ),
        ];
        for (found, name) in expected {
            assert_eq!(found, Some(name));
            assert!(
                super::find_contract(name).is_some(),
                "{name} 应能按名称找到"
            );
        }
        // 共享的嵌套类型不单独登记。
        assert_eq!(super::contract_name_of::<extract_cmd::TypeCount>(), None);
        assert_eq!(super::contract_name_of::<rule_cmd::PackIssue>(), None);
        // 参数类型拒绝未知字段。
        for name in [
            "cli.extract-run-params",
            "cli.extract-status-params",
            "cli.mention-list-params",
            "cli.mention-show-params",
            "cli.rule-list-params",
            "cli.rule-show-params",
            "cli.rule-test-params",
            "cli.rule-check-params",
            "cli.rule-import-params",
            "cli.rule-toggle-params",
            "cli.dict-list-params",
            "cli.dict-import-params",
            "cli.dict-remove-params",
        ] {
            let schema = super::find_contract(name).expect("已登记").schema();
            assert_eq!(schema["additionalProperties"], false, "{name} 拒绝未知字段");
        }
    }

    #[test]
    fn arc_007_contracts_are_found_by_type_and_by_name() {
        assert_eq!(
            super::contract_name_of::<super::system::DoctorReport>(),
            Some("cli.doctor-report")
        );
        assert_eq!(super::contract_name_of::<String>(), None, "未登记的类型");
        let found = super::find_contract("cli.doctor-report").expect("已登记");
        assert_eq!(found.name, "cli.doctor-report");
        assert!(super::find_contract("cli.no-such-contract").is_none());
    }
}
