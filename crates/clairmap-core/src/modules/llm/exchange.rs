//! 一次“问—答—校验”：按模板调用模型，取出 JSON，按 Schema 在本地校验（LLM-003）。`llm test` 的探测与任务队列共用。
//!
//! 结构化方式不被服务端接受（4xx）时退回 `strict_parse` 再试一次；输出不是合规的 JSON 时由调用方决定是否重试（队列重试一次）。

use clairmap_contracts::llm_cmd::StructuredMode;
use serde_json::Value;

use super::client::{self, CallError, Called, Target};
use super::gate::Purpose;
use super::net::http::HttpError;
use super::protocol::{self, Prompt};
use super::route::Profile;
use super::schema::{self, Validation};
use super::template::{ITEM_LEVEL_ENUMS, Template};

/// 一次问答的结果。
pub(crate) struct Answer {
    pub(crate) called: Called,
    /// 实际用的结构化方式。
    pub(crate) mode: StructuredMode,
    /// 通过 Schema 校验的输出；不合规（不是 JSON、不合 Schema、被截断）为 `None`。
    pub(crate) value: Option<Value>,
    /// 不合规的原因类别。
    pub(crate) invalid: Option<&'static str>,
}

/// 服务端是否拒绝了请求的结构化方式（OpenAI 的 `response_format`、Anthropic 的工具）。
fn rejected_mode(error: CallError) -> bool {
    matches!(
        error,
        CallError::Http {
            error: HttpError::Status(400 | 422),
            ..
        }
    )
}

/// 空闲超时：小模型在 CPU 上处理一段一两千字的提示词要几十秒，按输入长度放宽。
fn idle_for(user_chars: usize) -> std::time::Duration {
    std::time::Duration::from_secs(60 + (user_chars as u64) / 20)
}

/// 问一次。`mode` 是首选的结构化方式；被服务端拒绝时退回 `strict_parse`。
pub(crate) fn ask(
    target: &Target<'_>,
    purpose: Purpose,
    mode: StructuredMode,
    template: &Template,
    user: &str,
    profile: Profile,
    cancel: &dyn Fn() -> bool,
) -> Result<Answer, CallError> {
    let prompt = Prompt {
        system: &template.system,
        user,
        schema: &template.schema,
        schema_name: template.schema_name,
        max_tokens: profile.max_tokens,
    };
    let idle = idle_for(user.chars().count());
    let limits = client::limits(idle, idle * 4 + std::time::Duration::from_secs(300));
    let strict_prompt;
    let (called, mode) = match client::call(target, purpose, mode, &prompt, &limits, cancel) {
        Ok(called) => (called, mode),
        Err(error) if mode != StructuredMode::StrictParse && rejected_mode(error) => {
            // 退回：在系统提示末尾附上 Schema，要求只输出 JSON。
            strict_prompt = format!(
                "{}\n输出必须是符合下面 JSON Schema 的一个 JSON 对象，不要输出任何其他文字：\n{}",
                template.system, template.schema
            );
            let fallback = Prompt {
                system: &strict_prompt,
                ..prompt
            };
            (
                client::call(
                    target,
                    purpose,
                    StructuredMode::StrictParse,
                    &fallback,
                    &limits,
                    cancel,
                )?,
                StructuredMode::StrictParse,
            )
        }
        Err(error) => return Err(error),
    };
    let (value, invalid) = check(template, &called);
    Ok(Answer {
        called,
        mode,
        value,
        invalid,
    })
}

/// 校验输出。
fn check(template: &Template, called: &Called) -> (Option<Value>, Option<&'static str>) {
    if called.completion.truncated {
        return (None, Some("output_truncated"));
    }
    let Some(value) = protocol::parse_output(&called.completion.text) else {
        return (None, Some("invalid_json"));
    };
    let options = Validation {
        item_level_enum: ITEM_LEVEL_ENUMS,
    };
    match schema::validate(&template.schema, &value, options) {
        Ok(()) => (Some(value), None),
        Err(_) => (None, Some("schema_mismatch")),
    }
}
