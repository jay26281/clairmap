//! 提及命令：`mention list`、`mention show`（ADR-0039 D99；SEC-012）。
//!
//! 默认只读；显式披露先记项目审计。遮挡投影不公布原始坐标。
//! 值不进日志、审计与错误信息（LOG-004）。

use clairmap_contracts::extract_cmd::{
    MentionList, MentionListParams, MentionShowOutput, MentionShowParams,
};
use clairmap_contracts::{
    audit::{AuditAction, Via},
    cli::{CommandAdvice, ErrorCode},
};
use serde_json::Value;

use super::extract::mask_secrets;
use super::ingest::read_session;
use super::parse::resolve_document;
use super::project::command_error as project_error;
use super::{
    ArgSpec, CommandError, CommandSpec, Example, Group, MASK_ARG, PROJECT_ARG, REVEAL_ARG, Reply,
    Scope, WriteWhen, id_text, validate_display_flags,
};
use crate::Engine;
use crate::modules::project::ProjectError;
use crate::modules::{extract, ingest, project};

/// 命令组。
pub(super) const GROUPS: &[Group] = &[Group {
    name: "mention",
    summary: "提及：列出与查看抽取到的提及（值默认明文，遮挡模式下秘密类型整值遮挡）",
}];

/// 实体类型的序列化名称（契约 `EntityType` 的枚举，顺序同 `EntityType::ALL` 的 2.2 行序）。
pub(super) const ENTITY_TYPES: &[&str] = &[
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
    MASK_ARG,
    REVEAL_ARG,
];

const MENTION_SHOW_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("id", "提及", "提及 ID（men_ 加 32 位十六进制）").required(),
    PROJECT_ARG,
    MASK_ARG,
    REVEAL_ARG,
];

/// 提及命令的定义，顺序即完整帮助中的顺序（组顺序是 `extract`、`mention`、`rule`）。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::conditional_read::<MentionListParams, _>(
            "mention.list",
            "列出抽取到的提及（按文档、类型、规则或保留标记过滤，分页）",
            validate_list,
            &[WriteWhen {
                matches: |params| params.reveal,
                audit: &[AuditAction::Reveal],
            }],
            |engine, params| mention_list(engine, params).map(Reply::ok),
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
        .scope(Scope::Project)
        .needs_state()
        .sample(|_, _| serde_json::json!({"reveal": true}))
        .next_steps(mention_list_next_steps),
        CommandSpec::conditional_read::<MentionShowParams, _>(
            "mention.show",
            "查看一条提及：证据、同一区间上的其他候选与子提及",
            |params| validate_display_flags(params.mask, params.reveal),
            &[WriteWhen {
                matches: |params| params.reveal,
                audit: &[AuditAction::Reveal],
            }],
            |engine, params| mention_show(engine, &params).map(Reply::ok),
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
        .scope(Scope::Project)
        .needs_state()
        .sample(sample_mention),
    ]
}

fn validate_list(params: &MentionListParams) -> Result<(), CommandError> {
    validate_display_flags(params.mask, params.reveal)?;
    if let Some(cursor) = params.cursor.as_deref()
        && !extract::mention_cursor_is_valid(cursor)
    {
        return Err(CommandError::usage("游标无效")
            .with_hint("--cursor 只接受上一页结果里的 next_cursor，原样传回"));
    }
    Ok(())
}

fn mention_list(
    engine: &Engine,
    mut params: MentionListParams,
) -> Result<MentionList, CommandError> {
    validate_reveal_entry(engine, params.reveal)?;
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    if let Some(document) = params.doc.as_deref() {
        params.doc = Some(resolve_document(&session, document)?);
    }
    if params.reveal {
        return project::reveal(
            &runtime.project_env(),
            engine.env(),
            &session.id,
            |view, masked| {
                if let Some(doc) = params.doc.as_deref()
                    && ingest::document_origin(view, doc)?.is_none()
                {
                    return Err(ProjectError::StateChanged);
                }
                let plain = extract::mention_page(view, &params, false)?;
                // 每条明文行给源坐标；遮挡分支不交付源坐标。只计交付的顶层行，不扫描文档全文。
                let items = if masked {
                    plain.items.iter().filter(|row| row.span.is_some()).count() as u64
                } else {
                    0
                };
                Ok((plain, items))
            },
        )
        .map_err(project_error);
    }
    let masked = params.mask || mask_secrets(engine, &runtime, &session)?;
    let (page, incomplete) = session
        .db
        .read(|view| extract::mention_page_with_coverage(view, &params, masked))
        .map_err(super::extract::store_failure)?;
    mention_coverage_notice(engine, incomplete);
    Ok(page)
}

fn mention_show(
    engine: &Engine,
    params: &MentionShowParams,
) -> Result<MentionShowOutput, CommandError> {
    validate_reveal_entry(engine, params.reveal)?;
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    if params.reveal {
        return project::reveal(
            &runtime.project_env(),
            engine.env(),
            &session.id,
            |view, masked| {
                let (detail, _) = extract::mention_show_output(view, &params.id, false)?
                    .ok_or(ProjectError::NotFound)?;
                // 顶层为所请求的提及及其证据；遮挡投影省略其源区间。
                Ok((detail, u64::from(masked)))
            },
        )
        .map_err(|error| {
            if matches!(error, ProjectError::NotFound) {
                missing_mention()
            } else {
                project_error(error)
            }
        });
    }
    let masked = params.mask || mask_secrets(engine, &runtime, &session)?;
    let (detail, incomplete) = session
        .db
        .read(|view| extract::mention_show_output(view, &params.id, masked))
        .map_err(super::extract::store_failure)?
        .ok_or_else(missing_mention)?;
    mention_coverage_notice(engine, incomplete);
    Ok(detail)
}

fn mention_coverage_notice(engine: &Engine, incomplete: bool) {
    if incomplete {
        engine.push_advice(CommandAdvice::new(
            "mention.mask_coverage_incomplete",
            "部分内容无法核对敏感值覆盖，已整体遮挡相应的值",
        ));
    }
}

fn validate_reveal_entry(engine: &Engine, reveal: bool) -> Result<(), CommandError> {
    if reveal && !matches!(engine.via, Via::Cli | Via::Gui) {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "这条披露只允许本机命令行或图形界面发起",
        ));
    }
    Ok(())
}

fn missing_mention() -> CommandError {
    CommandError::new(ErrorCode::NotFound, "没有这条提及").with_hint(
        "运行 clairmap mention list 查看本项目抽取到的提及 ID；重抽取后消失的提及会被退役",
    )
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
    let Ok(added) = engine.run_command(
        "note.add",
        serde_json::json!({"text":"192.0.2.1", "no_parse":true}),
    ) else {
        return Value::Null;
    };
    let Some(document) = added.data["document_id"].as_str() else {
        return Value::Null;
    };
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
                document,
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
    serde_json::json!({ "id": MENTION_ID, "reveal": true })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::test_support::Env;
    use serde_json::json;

    // REQ: SEC-012
    // REQ: LOG-003
    // REQ: ARC-007
    #[test]
    fn sec_012_mention_show_uses_a_versioned_projection_and_audits_explicit_disclosure() {
        let env = Env::new();
        let engine = env.engine();
        let mut params = sample_mention_inner(&engine);
        let runtime = engine.runtime().expect("状态");
        let counts = runtime.audit_chain_counts();
        params["reveal"] = json!(false);
        let plain = engine
            .run_command("mention.show", params.clone())
            .expect("明文结果");
        assert!(
            plain.data["mention"]["span"].is_object() && plain.data.get("projection").is_none()
        );
        params["mask"] = json!(true);
        let display = engine
            .run_command("mention.show", params.clone())
            .expect("遮挡结果");
        assert_eq!(display.data["projection"], "mention_display_v1");
        assert!(!display.data.to_string().contains("192.0.2.1"));
        assert!(display.data["mention"].get("span").is_none());
        assert!(display.data["evidence"][0].get("span").is_none());
        assert_eq!(runtime.audit_chain_counts(), counts);
        params["reveal"] = json!(true);
        let error = engine
            .run_command("mention.show", params.clone())
            .expect_err("互斥");
        assert_eq!(error.code, ErrorCode::Usage);
        assert_eq!(runtime.audit_chain_counts(), counts);
        params["mask"] = json!(false);
        let disclosed = engine.run_command("mention.show", params).expect("披露");
        assert_eq!(disclosed.data, plain.data);
        let db = project::open_project_db(&runtime.project_env(), &runtime.default_project_id)
            .expect("项目库");
        let events = crate::modules::audit::list_events(&db).expect("项目链");
        let last = events.last().expect("事件");
        assert_eq!(last.action, "reveal");
        assert_eq!(last.detail, Some(json!({"items": 0})));
        let list = engine
            .run_command("mention.list", json!({}))
            .expect("提及列表");
        assert_eq!(
            list.data["items"][0]["block_id"],
            plain.data["mention"]["block_id"]
        );
        assert_eq!(list.data["items"][0]["span"], plain.data["mention"]["span"]);
    }
}
