//! 提及命令：`mention list`、`mention show`（ADR-0039 D99；SEC-012）。
//!
//! 只读。带值的输出（[`MentionList`]、[`MentionDetail`]）刻意不实现 `Debug`；值默认明文显示（D17），
//! `display.mask_secrets` 生效时秘密类型的原文与规范值整值替换为固定占位（不透露长度），输出的 `masked` 为真。
//! 值不进日志、审计与错误信息（LOG-004）。

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::extract_cmd::{
    MentionDetail, MentionList, MentionListParams, MentionShowParams,
};
use serde_json::Value;

use super::extract::mask_secrets;
use super::ingest::read_session;
use super::parse::resolve_document;
use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, Reply, Scope, id_text,
};
use crate::Engine;
use crate::modules::extract;

/// 命令组。
pub(super) const GROUPS: &[Group] = &[Group {
    name: "mention",
    summary: "提及：列出与查看抽取到的提及（值默认明文，遮挡模式下秘密类型整值遮挡）",
}];

/// 实体类型的序列化名称（契约 `EntityType` 的枚举，顺序同 `EntityType::ALL` 的 2.2 行序）。
const ENTITY_TYPES: &[&str] = &[
    "ip",
    "cidr",
    "domain",
    "url",
    "mac",
    "email",
    "phone",
    "id_card",
    "bank_card",
    "uscc",
    "account",
    "credential",
    "private_key",
    "access_key",
    "connection_string",
    "password_hash",
    "certificate",
    "host",
    "business_system",
    "person",
    "organization",
    "department",
    "service",
    "web_path",
    "asn",
    "wifi",
    "network_zone",
    "mobile_app",
    "mini_program",
    "official_account",
    "app_id",
    "chat_group",
    "device_serial",
    "remote_access_id",
    "mobile_device_id",
    "facility",
    "product",
    "database",
    "file_share",
    "file_path",
    "code_repo",
    "container_image",
    "file_hash",
    "data_asset",
    "cloud_account",
    "cloud_resource",
    "object_bucket",
    "k8s_cluster",
    "user_group",
    "ad_domain",
    "public_key",
    "webhook",
    "id_document",
    "social_account",
    "member_no",
    "vehicle_id",
    "address",
    "financial_account",
    "vulnerability",
    "reported_issue",
    "threat_entity",
    "filing_number",
];

const MENTION_LIST_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::option(
        "doc",
        "文档",
        "只列这一份文档的提及（文档 ID 或前缀，规则同 doc show）",
    ),
    ArgSpec::option(
        "entity_type",
        "类型",
        "只列这一实体类型的提及（如 ip、email、credential）",
    )
    .choices(ENTITY_TYPES),
    ArgSpec::option(
        "rule",
        "规则",
        "只列这条规则命中的提及，写作 <包 ID>/<规则 ID>",
    ),
    ArgSpec::option(
        "flag",
        "标记",
        "只列带这个保留标记的提及：example（示例值）、partial（掩码值）、unbound（裸端口）",
    )
    .choices(&["example", "partial", "unbound"]),
    ArgSpec::flag("include_retired", "也列出已退役（墓碑）的提及"),
    ArgSpec::option("limit", "条数", "至多列出的条数；缺省 50，上限 1000").integer(),
    ArgSpec::option("cursor", "游标", "上一页的 next_cursor；缺省从头开始"),
];

const MENTION_SHOW_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("id", "提及", "提及 ID（men_ 加 32 位十六进制）").required(),
    PROJECT_ARG,
];

/// 提及命令的定义，顺序即完整帮助中的顺序（组顺序是 `extract`、`mention`、`rule`）。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "mention.list",
            "列出抽取到的提及（按文档、类型、规则或保留标记过滤，分页）",
            |engine, params: MentionListParams| mention_list(engine, &params).map(Reply::ok),
        )
        .args(MENTION_LIST_ARGS)
        .examples(&[
            Example {
                note: "列出最近的提及（缺省 50 条）",
                command: "clairmap mention list",
            },
            Example {
                note: "只看某一份文档里的 IP 提及",
                command: "clairmap mention list --doc doc_0192f3c1 --entity-type ip",
            },
            Example {
                note: "只看某一类规则的命中",
                command: "clairmap mention list --rule clairmap.network/ipv4",
            },
            Example {
                note: "只看示例值与占位符（example 标记），以 JSON 输出",
                command: "clairmap mention list --flag example --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .next_steps(mention_list_next_steps),
        CommandSpec::engine(
            "mention.show",
            "查看一条提及：证据、同一区间上的其他候选与子提及",
            |engine, params: MentionShowParams| mention_show(engine, &params).map(Reply::ok),
        )
        .args(MENTION_SHOW_ARGS)
        .examples(&[
            Example {
                note: "按提及 ID 查看",
                command: "clairmap mention show men_0192f3c17a2e7b108c3d5e4f60718293",
            },
            Example {
                note: "以 JSON 输出，便于脚本与 agent 读取",
                command: "clairmap mention show men_0192f3c17a2e7b108c3d5e4f60718293 --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .sample(sample_mention),
    ]
}

fn mention_list(engine: &Engine, params: &MentionListParams) -> Result<MentionList, CommandError> {
    if let Some(cursor) = params.cursor.as_deref()
        && !extract::mention_cursor_is_valid(cursor)
    {
        // 错误信息不回显游标本身（它编码的是文档、块与提及的 ID）。
        return Err(CommandError::new(ErrorCode::Usage, "游标无效")
            .with_hint("--cursor 只接受上一页结果里的 next_cursor，原样传回"));
    }
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let masked = mask_secrets(engine, &runtime, &session)?;
    let mut filter = params.clone();
    if let Some(document) = filter.doc.as_deref() {
        // `mention list --doc` 要完整的文档 ID：前缀在这里解析（含糊时报冲突）。
        filter.doc = Some(resolve_document(&session, document)?);
    }
    session
        .db
        .read(|view| extract::mention_page(view, &filter, masked))
        .map_err(super::extract::store_failure)
}

fn mention_show(
    engine: &Engine,
    params: &MentionShowParams,
) -> Result<MentionDetail, CommandError> {
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let masked = mask_secrets(engine, &runtime, &session)?;
    let detail = session
        .db
        .read(|view| extract::mention_detail(view, &params.id, masked))
        .map_err(super::extract::store_failure)?;
    detail.ok_or_else(|| {
        CommandError::new(ErrorCode::NotFound, "没有这条提及").with_hint(
            "运行 clairmap mention list 查看本项目抽取到的提及 ID；重抽取后消失的提及会被退役",
        )
    })
}

/// `mention list` 的下一步建议：给出第一行的提及 ID（系统生成，经 [`id_text`] 校验），或提示怎么过滤。
fn mention_list_next_steps(data: &Value) -> Vec<String> {
    if let Some(id) = id_text(data, "/items/0/id") {
        return vec![format!(
            "clairmap mention show {id}  # 查看这条提及的证据与候选"
        )];
    }
    vec![
        "clairmap extract status  # 查看抽取队列与按类型的提及数".to_string(),
        "clairmap mention list --limit 100  # 多看几条".to_string(),
    ]
}

/// 一致性测试用的示例参数：先初始化，再往当前项目库里直接写一条提及（不经解析与规则引擎）。
/// 只在测试构建里编译（`CommandSpec::sample` 只在测试构建里存在）。
fn sample_mention(engine: &Engine, _scratch: &std::path::Path) -> Value {
    #[cfg(any(test, feature = "test-support"))]
    {
        sample_mention_inner(engine)
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        let _ = engine;
        Value::Null
    }
}

/// 真正造状态的示例（只在测试构建与 `test-support` 特性下编译）：直接经抽取模块的测试辅助写一条提及。
#[cfg(any(test, feature = "test-support"))]
fn sample_mention_inner(engine: &Engine) -> Value {
    const MENTION_ID: &str = "men_00000000000000000000000000000001";
    let _ = engine.run_command("init", Value::Null);
    let Ok(runtime) = engine.runtime() else {
        return Value::Null;
    };
    let Ok(session) = crate::modules::project::open_session_for_write_as(
        &runtime.project_env(),
        &runtime.default_project_id,
        clairmap_contracts::audit::AuditAction::Extract,
    ) else {
        return Value::Null;
    };
    let _ = session.db.write(
        crate::infra::db::OpSpec::new(clairmap_contracts::audit::AuditAction::Extract, session.via),
        |tx| -> Result<(), crate::infra::db::SqlError> {
            extract::probe_mentions(
                tx,
                "doc_00000000000000000000000000000001",
                &[extract::ProbeMention {
                    id: MENTION_ID,
                    block_id: "blk_00000000000000000000000000000001",
                    span: clairmap_contracts::common::Span { start: 0, end: 8 },
                    entity_type: clairmap_contracts::ontology::EntityType::Ip,
                    raw: "192.0.2.1",
                    normalized: "192.0.2.1",
                }],
            )
        },
    );
    serde_json::json!({ "id": MENTION_ID })
}
