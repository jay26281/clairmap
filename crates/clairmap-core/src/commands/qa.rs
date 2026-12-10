//! 项目问答的登记。接入命令体之前保留定义，能力发现只枚举已开放的命令。

use clairmap_contracts::{audit::AuditAction, cli::ErrorCode, qa_cmd::*};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{
    ArgSpec, CommandError, CommandSpec, Confirmation, Effect, Example, Group, Handler, PROJECT_ARG,
    Scope, YES_ARG,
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
    ArgSpec::option("retry", "轮ID", "使用原轮的问题与上下文边界"),
    ArgSpec::option("config", "名称", "模型配置名"),
    ArgSpec::option("about", "类型:ID", "本项目内的对象"),
];

pub(super) fn specs() -> Vec<CommandSpec> {
    use AuditAction as A;
    vec![
        pending::<QaCreateParams, QaConversation>("qa.create", "新建会话")
            .effect(Effect::Write)
            .audit(&[A::QaConversationChange])
            .args(&[PROJECT_ARG, TITLE])
            .examples(&[Example {
                note: "以缺省标题开始一段对话",
                command: "clairmap qa create",
            }]),
        pending::<QaListParams, QaList>("qa.list", "列出本项目的会话")
            .args(&[PROJECT_ARG, LIMIT, CURSOR])
            .examples(&[Example {
                note: "查看最近的会话",
                command: "clairmap qa list",
            }]),
        pending::<QaShowParams, QaShow>("qa.show", "查看会话历史")
            .args(SHOW_ARGS)
            .examples(&[Example {
                note: "查看最近一页历史",
                command: "clairmap qa show <会话ID>",
            }]),
        pending::<QaRenameParams, QaConversation>("qa.rename", "修改会话标题")
            .effect(Effect::Write)
            .audit(&[A::QaConversationChange])
            .args(RENAME_ARGS)
            .examples(&[Example {
                note: "为会话设置新标题",
                command: "clairmap qa rename <会话ID> --title 资料核对",
            }]),
        pending::<QaDeleteParams, QaDelete>("qa.delete", "删除会话")
            .effect(Effect::Destructive)
            .audit(&[A::QaConversationChange])
            .args(&[PROJECT_ARG, CONVERSATION, YES_ARG])
            .confirm(pending_confirmation)
            .examples(&[Example {
                note: "确认后删除会话",
                command: "clairmap qa delete <会话ID>",
            }]),
        ask(),
        pending::<QaCancelParams, QaCancel>("qa.cancel", "请求停止问答")
            .effect(Effect::Write)
            .audit(&[A::QaCancel])
            .args(&[PROJECT_ARG, TURN])
            .examples(&[Example {
                note: "向当前轮次提交取消请求",
                command: "clairmap qa cancel <轮ID>",
            }]),
        pending::<QaCiteParams, QaCitation>("qa.cite", "复查引用与原文定位")
            .args(CITE_ARGS)
            .examples(&[Example {
                note: "复查指定引用",
                command: "clairmap qa cite <轮ID> <引用ID>",
            }]),
    ]
}

fn ask() -> CommandSpec {
    use AuditAction as A;
    let mut spec = pending::<QaAskParams, QaTurn>("qa.ask", "提问或重新生成一轮回答")
        .effect(Effect::Write)
        .audit(&[A::QaTurn, A::QaTool, A::QaSend, A::LlmCall, A::LlmDispatch])
        .args(ASK_ARGS)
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
    let retry = properties.remove("retry_of").expect("重跑轮次字段");
    properties.insert("retry".into(), retry);
    properties.insert("stdin".into(), json!({"type": "boolean"}));
    properties.insert("about".into(), json!({"type": "string"}));
}

fn pending<P: DeserializeOwned + 'static, O: Serialize + 'static>(
    name: &'static str,
    summary: &'static str,
) -> CommandSpec {
    let mut spec = CommandSpec::engine::<P, O>(name, summary, |_, _| Err(unavailable()))
        .scope(Scope::Project)
        .needs_state();
    if let Handler::Engine(handler) = &mut spec.handler {
        handler.available = false;
        handler.local_only = true;
    }
    spec
}

fn pending_confirmation(_: &Engine, _: &Value) -> Result<Confirmation, CommandError> {
    Err(unavailable())
}

fn unavailable() -> CommandError {
    CommandError::new(ErrorCode::Denied, "该命令尚未开放。")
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
    fn arc_007_qa_pending_commands_are_hidden_and_refused_before_startup() {
        let env = Env::new();
        let engine = env.engine();
        assert!(!groups().iter().any(|group| group.name == "qa"));
        for spec in specs() {
            assert!(
                !registry()
                    .iter()
                    .any(|available| available.name == spec.name)
            );
            assert!(!find(spec.name).expect("问答定义").is_available());
            let Err(error) = engine.run_command(spec.name, Value::Null) else {
                panic!("未开放的命令应拒绝调用");
            };
            assert_eq!(error.code, ErrorCode::Denied);
            assert_eq!(error.message, "该命令尚未开放。");
        }
        let Err(error) = engine.confirmation("qa.delete", Value::Null) else {
            panic!("未开放的命令应拒绝准备确认");
        };
        assert_eq!(error.message, "该命令尚未开放。");
        assert!(!env.data_dir().exists());
        assert!(!env.key_dir().exists());
    }
}
