//! 对外数据契约（ARC-006）。
//!
//! 本 crate 只定义数据结构，不做任何 I/O。所有对外交换的数据（worker 输出的 IR、插件协议、
//! 规则包、审计事件、CLI `--json` 输出、配置文件、密钥文件）都以这里的 Rust 类型为唯一来源，
//! 由 `cargo xtask schema` 生成 `schemas/` 下的 JSON Schema（2020-12）。
//!
//! 新增对外数据结构时：在对应模块定义类型，在该模块的 `contracts()` 里登记一行，再运行 `cargo xtask schema`。
//! 新增一个契约文件时：文件里写自己的 `contracts()`，在下面的 `pub mod` 清单与 [`registry`] 里各加一行（都按字母顺序）。
//!
//! 携带明文内容的类型（IR 的块、提及、实体等）刻意不实现 `Debug`，
//! 防止被意外打印到日志或错误信息中（LOG-004）。

pub mod audit;
pub mod classify;
pub mod cli;
pub mod common;
pub mod config;
pub mod config_cmd;
pub mod dictionary;
pub mod entity;
pub mod extract_cmd;
pub mod finding;
pub mod graph;
pub mod ingest;
pub mod ir;
pub mod keystore;
pub mod llm_cmd;
pub mod location;
pub mod log_cmd;
pub mod markdown_tables;
pub mod mcp;
pub mod navigation;
pub mod note;
pub mod ocr;
pub mod ontology;
pub mod parse_cmd;
pub mod password_cmd;
pub mod pipeline;
pub mod plugin;
pub mod project;
pub mod qa_cmd;
pub mod read_as;
pub mod registered;
pub mod relation;
pub mod reparse_changed;
pub mod riskpack;
pub mod rule_cmd;
pub mod rulepack;
pub mod search;
pub mod search_filter;
pub mod search_query;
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

/// 登记一个契约。各契约文件的 `contracts()` 用它（私有项对子模块可见）。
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
    // 一个契约文件一行，按文件名的字母顺序。契约登记在各文件自己的 `contracts()` 里：新增类型只改它所在的文件；
    // 新增文件在这里加一行（一行一项，位置由字母顺序定，两条开发线各加一个文件不会改到同一处）。
    let mut contracts = Vec::new();
    contracts.extend(audit::contracts());
    contracts.extend(classify::contracts());
    contracts.extend(cli::contracts());
    contracts.extend(config::contracts());
    contracts.extend(config_cmd::contracts());
    contracts.extend(dictionary::contracts());
    contracts.extend(entity::contracts());
    contracts.extend(extract_cmd::contracts());
    contracts.extend(finding::contracts());
    contracts.extend(graph::contracts());
    contracts.extend(ingest::contracts());
    contracts.extend(ir::contracts());
    contracts.extend(keystore::contracts());
    contracts.extend(llm_cmd::contracts());
    contracts.extend(location::contracts());
    contracts.extend(log_cmd::contracts());
    contracts.extend(mcp::contracts());
    contracts.extend(navigation::contracts());
    contracts.extend(note::contracts());
    contracts.extend(ontology::contracts());
    contracts.extend(parse_cmd::contracts());
    contracts.extend(password_cmd::contracts());
    contracts.extend(pipeline::contracts());
    contracts.extend(plugin::contracts());
    contracts.extend(project::contracts());
    contracts.extend(qa_cmd::contracts());
    contracts.extend(relation::contracts());
    contracts.extend(reparse_changed::contracts());
    contracts.extend(riskpack::contracts());
    contracts.extend(rule_cmd::contracts());
    contracts.extend(rulepack::contracts());
    contracts.extend(search::contracts());
    contracts.extend(search_filter::contracts());
    contracts.extend(search_query::contracts());
    contracts.extend(system::contracts());
    contracts.extend(worker::contracts());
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
        // 这里不写死总数：写死的话每加一个契约都要改同一行，两条开发线一起加就冲突。
        // 登记表多了、少了哪一个，由 `cargo xtask schema --check` 对照 `schemas/` 发现；
        // 写了 `contracts()` 却没有接进 `registry()` 的文件，编译时有“函数未使用”的警告，CI 里警告即失败。
        assert!(names.contains("cli.envelope") && names.contains("worker.task"));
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
