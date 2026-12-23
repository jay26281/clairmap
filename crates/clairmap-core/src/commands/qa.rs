//! 本机项目问答的命令登记、历史查询与受审计的会话管理。

mod ask;
mod history;

use clairmap_contracts::{audit::AuditAction, cli::ErrorCode, qa_cmd::*};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{
    ArgSpec, CommandError, CommandSpec, Confirmation, Effect, Example, Group, Handler, PROJECT_ARG,
    Reply, Scope, YES_ARG,
};
use crate::Engine;

pub(super) const GROUPS: &[Group] = &[Group {
    name: "qa",
    summary: "查看和管理当前项目的问答",
}];

const CONVERSATION: ArgSpec =
    ArgSpec::positional("conversation_id", "会话ID", "会话完整 ID").required();
const TURN: ArgSpec = ArgSpec::positional("turn_id", "轮ID", "轮次完整 ID").required();
const TITLE: ArgSpec = ArgSpec::option("title", "标题", "单行会话标题，最多 256 字节");
const LIMIT: ArgSpec = ArgSpec::option("limit", "N", "每页条数（1–100，默认 20）").integer();
const CURSOR: ArgSpec = ArgSpec::option("cursor", "游标", "上一页返回的游标");
const SHOW_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    CONVERSATION,
    ArgSpec::option("turn", "轮ID", "只看指定轮次"),
    LIMIT,
    CURSOR,
];
const RENAME_ARGS: &[ArgSpec] = &[PROJECT_ARG, CONVERSATION, TITLE.required()];
const CITE_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    TURN,
    ArgSpec::positional("citation_id", "引用ID", "该轮签发的引用句柄").required(),
];
const ASK_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    CONVERSATION,
    ArgSpec::flag("stdin", "从标准输入读取 UTF-8 问题"),
    super::entity::CURRENT,
    super::split_confirmation::ARG,
    ArgSpec::option("retry", "轮ID", "使用原轮的问题与上下文边界"),
    ArgSpec::option("config", "名称", "模型配置名"),
    ArgSpec::option(
        "about",
        "对象或选区",
        "本项目内的类型:ID，或原文选区的 JSON 锚点",
    ),
];

pub(super) fn specs() -> Vec<CommandSpec> {
    use AuditAction as A;
    vec![
        command("qa.create", "新建会话", history::create)
            .effect(Effect::Write)
            .audit(&[A::QaConversationChange])
            .args(&[PROJECT_ARG, TITLE])
            .sample(|_, _| json!({}))
            .examples(&[Example {
                note: "以缺省标题开始一段对话",
                command: "clairmap qa create",
            }]),
        command("qa.list", "列出本项目的会话", history::list)
            .args(&[PROJECT_ARG, LIMIT, CURSOR])
            .sample(|engine, _| { sample_conversation(engine); json!({}) })
            .examples(&[Example {
                note: "查看最近的会话",
                command: "clairmap qa list",
            }]),
        command("qa.show", "查看会话历史", history::show)
            .args(SHOW_ARGS)
            .sample(|engine, _| json!({"conversation_id":sample_conversation(engine)}))
            .examples(&[Example {
                note: "查看最近一页历史",
                command: "clairmap qa show <会话ID>",
            }]),
        command("qa.rename", "修改会话标题", history::rename)
            .effect(Effect::Write)
            .audit(&[A::QaConversationChange])
            .args(RENAME_ARGS)
            .sample(|engine, _| json!({"conversation_id":sample_conversation(engine),"title":"示例标题"}))
            .examples(&[Example {
                note: "为会话设置新标题",
                command: "clairmap qa rename <会话ID> --title 资料核对",
            }]),
        command("qa.delete", "删除会话", history::delete)
            .effect(Effect::Destructive)
            .audit(&[A::QaConversationChange])
            .args(&[PROJECT_ARG, CONVERSATION, YES_ARG])
            .sample(|engine, _| json!({"conversation_id":sample_conversation(engine),"yes":true}))
            .confirm(history::confirm_delete)
            .examples(&[Example {
                note: "确认后删除会话",
                command: "clairmap qa delete <会话ID>",
            }]),
        ask(),
        command("qa.cancel", "请求停止问答", history::cancel)
            .effect(Effect::Write)
            .audit(&[A::QaCancel])
            .args(&[PROJECT_ARG, TURN])
            .sample(|engine, _| json!({"turn_id":sample_turn(engine)}))
            .examples(&[Example {
                note: "向当前轮次提交取消请求",
                command: "clairmap qa cancel <轮ID>",
            }]),
        command("qa.cite", "复查引用与原文定位", history::cite)
            .args(CITE_ARGS)
            .sample(|engine, _| json!({"turn_id":sample_turn(engine),"citation_id":"r_unknown"}))
            .examples(&[Example {
                note: "复查指定引用",
                command: "clairmap qa cite <轮ID> <引用ID>",
            }]),
    ]
}

fn ask() -> CommandSpec {
    use AuditAction as A;
    let mut spec = CommandSpec::engine_with_stream(
        "qa.ask",
        "提问或重新生成一轮回答",
        ask::preflight,
        &[],
        ask::run,
    )
    .scope(Scope::Project)
    .needs_state()
    .local_only()
    .effect(Effect::Write)
    .audit(&[A::QaTurn, A::QaTool, A::QaSend, A::LlmCall, A::LlmDispatch])
    .args(ASK_ARGS)
    .sample(|engine, _| sample_ask(engine))
    .examples(&[Example {
        note: "从标准输入读取问题并指定配置",
        command: "clairmap qa ask <会话ID> --stdin --config <名称>",
    }]);
    if let Handler::Engine(handler) = &mut spec.handler {
        handler.stream_output = clairmap_contracts::contract_name_of::<QaStreamEvent>();
        handler.cli_schema = Some(ask_cli_schema);
    }
    spec
}

/// 对照 CLI 形态用的投影。问答参数契约仍描述由适配层转成的业务参数。
fn ask_cli_schema(schema: &mut Value) {
    let properties = schema["properties"].as_object_mut().expect("问答参数字段");
    properties.remove("question");
    properties.remove("expected_model");
    let retry = properties.remove("retry_of").expect("重跑轮次字段");
    properties.insert("retry".into(), retry);
    properties.insert("stdin".into(), json!({"type": "boolean"}));
    properties.insert("about".into(), json!({"type": "string"}));
}

fn command<P: DeserializeOwned + 'static, O: Serialize + 'static>(
    name: &'static str,
    summary: &'static str,
    run: fn(&Engine, P) -> Result<Reply<O>, CommandError>,
) -> CommandSpec {
    CommandSpec::engine(name, summary, run)
        .scope(Scope::Project)
        .needs_state()
        .local_only()
}

fn not_found() -> CommandError {
    CommandError::new(ErrorCode::NotFound, "会话、轮次或引用不可用")
}

fn conflict() -> CommandError {
    CommandError::new(ErrorCode::Conflict, "会话中仍有正在进行的问答")
}

fn check_id(id: &str) -> Result<(), CommandError> {
    if crate::infra::ids::is_uuid_v7(id) {
        Ok(())
    } else {
        Err(CommandError::usage("须提供完整的问答 ID"))
    }
}

fn new_id() -> Result<String, crate::infra::db::SqlError> {
    crate::infra::ids::uuid_v7().map_err(|_| crate::infra::db::SqlError::id_unavailable())
}

fn storage(error: impl Into<crate::infra::db::DbError>) -> CommandError {
    super::search::fixed_error(error.into())
}

fn sample_conversation(engine: &Engine) -> Value {
    engine
        .run_command("qa.create", json!({}))
        .expect("示例会话")
        .data["conversation_id"]
        .clone()
}

fn sample_ask(engine: &Engine) -> Value {
    engine
        .run_command(
            "llm.config-add",
            json!({
                "name":"qa-sample", "protocol":"openai", "base_url":"http://127.0.0.1:9/v1",
                "model":"sample-model", "tier":1,
            }),
        )
        .expect("添加回环示例配置");
    json!({"conversation_id":sample_conversation(engine),"question":"示例问题","config":"qa-sample"})
}

fn sample_turn(engine: &Engine) -> Value {
    engine
        .run_command("qa.ask", sample_ask(engine))
        .expect("示例轮已提交终态")
        .data["turn_id"]
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{find, groups, registry, validate};
    use crate::runtime::test_support::Env;
    use clairmap_contracts::audit::Via;

    #[test]
    fn arc_007_qa_registry_contracts_match() {
        let specs = specs();
        let problems = validate(&specs, GROUPS);
        assert!(problems.is_empty(), "{problems:?}");
        let expected = [
            (
                "qa.create",
                "cli.qa-create-params",
                "cli.qa-conversation",
                Effect::Write,
            ),
            (
                "qa.list",
                "cli.qa-list-params",
                "cli.qa-list",
                Effect::ReadOnly,
            ),
            (
                "qa.show",
                "cli.qa-show-params",
                "cli.qa-show",
                Effect::ReadOnly,
            ),
            (
                "qa.rename",
                "cli.qa-rename-params",
                "cli.qa-conversation",
                Effect::Write,
            ),
            (
                "qa.delete",
                "cli.qa-delete-params",
                "cli.qa-delete",
                Effect::Destructive,
            ),
            ("qa.ask", "cli.qa-ask-params", "cli.qa-turn", Effect::Write),
            (
                "qa.cancel",
                "cli.qa-cancel-params",
                "cli.qa-cancel",
                Effect::Write,
            ),
            (
                "qa.cite",
                "cli.qa-cite-params",
                "cli.qa-citation",
                Effect::ReadOnly,
            ),
        ];
        assert_eq!(specs.len(), expected.len());
        for (name, params, output, effect) in expected {
            let spec = find(name).expect("问答命令已登记");
            assert_eq!(spec.params, Some(params));
            assert_eq!(spec.output, Some(output));
            assert_eq!(spec.effect, effect);
            assert_eq!(spec.scope, Scope::Project);
            assert_eq!(spec.is_long_operation(), name == "qa.ask");
            assert_eq!(
                spec.stream_output(),
                (name == "qa.ask").then_some("cli.qa-stream-event")
            );
            for via in [
                Via::Cli,
                Via::Gui,
                Via::Mcp,
                Via::Api,
                Via::Watch,
                Via::Plugin,
                Via::Sync,
            ] {
                assert_eq!(spec.allows_via(via), matches!(via, Via::Cli | Via::Gui));
            }
            assert_eq!(spec.mcp_tool(), None);
            assert_eq!(spec.api_path(), None);
        }
    }

    #[test]
    fn arc_007_qa_capabilities_are_local() {
        let env = Env::new();
        let engine = env.engine().with_via(Via::Mcp);
        assert!(groups().iter().any(|group| group.name == "qa"));
        for spec in specs() {
            assert!(
                registry()
                    .iter()
                    .any(|available| available.name == spec.name)
            );
            assert!(find(spec.name).unwrap().is_available());
            let Err(error) = engine.run_command(spec.name, Value::Null) else {
                panic!("远程入口应拒绝问答命令");
            };
            assert_eq!(error.code, ErrorCode::Denied);
        }
        assert!(!env.data_dir().exists());
        assert!(!env.key_dir().exists());
    }
}
