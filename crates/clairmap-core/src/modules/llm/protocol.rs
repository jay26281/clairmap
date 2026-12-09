//! 两种协议的请求与流式响应（LLM-001、LLM-003；ADR-0041 D108）：OpenAI 兼容的 `chat/completions` 与 Anthropic 的 `messages`。
//!
//! - 请求一律 `stream: true`、温度 0；系统提示放在最前、各任务固定不变（便于服务端的前缀缓存）；
//! - 结构化输出：OpenAI 兼容用 `response_format: json_schema`（`strict`），Anthropic 用一个强制调用的工具（`tool_choice`），
//!   两者都不支持时退回“只按提示要求 JSON、本地严格解析”（`strict_parse`）。不管哪种，输出都在本地按 Schema 再校验一遍；
//! - 关思考：仅使用探针确认的一个扩展字段。未探测或在线服务不带扩展字段（ADR-0042 D115）。
//! - 响应按 SSE 逐段解析，同时兼容服务端忽略 `stream` 直接返回一个 JSON 的情况。
//!
//! 本模块只拼装与解析字节，不联网（联网在 [`super::client`]）。

use clairmap_contracts::llm_cmd::{LlmProtocol, StructuredMode};
use serde_json::{Value, json};
use zeroize::Zeroizing;

/// Anthropic 协议的版本头。
const ANTHROPIC_VERSION: &str = "2023-06-01";

/// 一次调用的提示。
pub(crate) struct Prompt<'a> {
    pub(crate) system: &'a str,
    pub(crate) user: &'a str,
    /// 输出的 JSON Schema。
    pub(crate) schema: &'a Value,
    /// Schema 的名字（OpenAI 的 `json_schema.name`、Anthropic 的工具名）：`[a-z_]`。
    pub(crate) schema_name: &'a str,
    /// 输出 token 上限。
    pub(crate) max_tokens: u32,
}

/// 拼好的请求：路径（接在 Base URL 的路径之后）、请求头与请求体。
pub(crate) struct Request {
    pub(crate) path: &'static str,
    /// 请求头的值。带 API Key 的那一个用完清零，所以一律用 [`Zeroizing`]。
    pub(crate) headers: Vec<(&'static str, Zeroizing<String>)>,
    pub(crate) body: Vec<u8>,
}

/// 调用参数的摘要（记进 `llm_call.params`；不含 Key 与地址）。
pub(crate) fn params_summary_for_ir(
    mode: StructuredMode,
    max_tokens: u32,
    thinking: Thinking,
    parse_generation: u32,
) -> String {
    let mut value = json!({
        "temperature": 0,
        "max_tokens": max_tokens,
        "structured": mode,
        "thinking_off": thinking != Thinking::Omit,
        "thinking": thinking,
        "stream": true,
        "parse_generation": parse_generation,
    });
    value.sort_all_objects();
    value.to_string()
}

/// 每次最多发送一种关思考参数。`Omit` 不发送扩展参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Thinking {
    Template,
    Think,
    Effort,
    Omit,
}

/// 拼请求。`api_key` 只放进请求头（不进请求体与任何记录）。
pub(crate) fn build(
    protocol: LlmProtocol,
    model: &str,
    thinking: Thinking,
    mode: StructuredMode,
    api_key: Option<&str>,
    prompt: &Prompt<'_>,
) -> Request {
    let mut headers = vec![
        (
            "Content-Type",
            Zeroizing::new("application/json".to_string()),
        ),
        ("Accept", Zeroizing::new("text/event-stream".to_string())),
    ];
    let mut body = match protocol {
        LlmProtocol::Openai => {
            if let Some(key) = api_key {
                headers.push(("Authorization", Zeroizing::new(format!("Bearer {key}"))));
            }
            let mut body = json!({
                "model": model,
                "messages": [
                    {"role": "system", "content": prompt.system},
                    {"role": "user", "content": prompt.user},
                ],
                "temperature": 0,
                "max_tokens": prompt.max_tokens,
                "stream": true,
                "stream_options": {"include_usage": true},
            });
            if mode == StructuredMode::JsonSchema {
                body["response_format"] = json!({
                    "type": "json_schema",
                    "json_schema": {"name": prompt.schema_name, "strict": true, "schema": prompt.schema},
                });
            }
            body
        }
        LlmProtocol::Anthropic => {
            if let Some(key) = api_key {
                headers.push(("x-api-key", Zeroizing::new(key.to_string())));
            }
            headers.push((
                "anthropic-version",
                Zeroizing::new(ANTHROPIC_VERSION.to_string()),
            ));
            let mut body = json!({
                "model": model,
                "max_tokens": prompt.max_tokens,
                "system": prompt.system,
                "messages": [{"role": "user", "content": prompt.user}],
                "temperature": 0,
                "stream": true,
            });
            if mode == StructuredMode::ToolSchema {
                body["tools"] = json!([{
                    "name": prompt.schema_name,
                    "description": "按要求的结构提交结果",
                    "input_schema": prompt.schema,
                }]);
                body["tool_choice"] = json!({"type": "tool", "name": prompt.schema_name});
            }
            body
        }
    };
    match thinking {
        Thinking::Template => body["chat_template_kwargs"] = json!({"enable_thinking": false}),
        Thinking::Think => body["think"] = json!(false),
        Thinking::Effort => body["reasoning_effort"] = json!("none"),
        Thinking::Omit => {}
    }
    Request {
        path: match protocol {
            LlmProtocol::Openai => "/chat/completions",
            LlmProtocol::Anthropic => "/v1/messages",
        },
        headers,
        body: serde_json::to_vec(&body).unwrap_or_default(),
    }
}

/// 协议的首选结构化方式。
pub(crate) fn preferred_mode(protocol: LlmProtocol) -> StructuredMode {
    match protocol {
        LlmProtocol::Openai => StructuredMode::JsonSchema,
        LlmProtocol::Anthropic => StructuredMode::ToolSchema,
    }
}

/// 一次调用的结果（从流里拼出来的）。
#[derive(Debug, Clone, Default)]
pub(crate) struct Completion {
    /// 模型的输出文本（工具调用时是工具输入的 JSON 文本）。
    pub(crate) text: String,
    pub(crate) prompt_tokens: Option<u64>,
    pub(crate) output_tokens: Option<u64>,
    /// llama.cpp 的 `timings`（token/秒）；其他服务没有。
    pub(crate) prompt_tps: Option<f64>,
    pub(crate) generate_tps: Option<f64>,
    /// 首个非空生成增量到达的时间（整体 JSON 响应没有这个信号）。
    pub(crate) first_delta: Option<std::time::Duration>,
    /// 响应里有思考段，不保留思考内容。
    pub(crate) reasoning: bool,
    /// 因输出上限被截断（OpenAI 的 `length`、Anthropic 的 `max_tokens`）。
    pub(crate) truncated: bool,
}

/// 解析失败的类别（只有类别）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProtocolError {
    /// 不是合法的 SSE / JSON。
    Malformed,
    /// 服务端在流里报了错。
    Server,
    /// 输出超过本地上限。
    TooLarge,
    /// 流在第一个生成增量前结束。
    Incomplete,
}

impl ProtocolError {
    pub(crate) fn class(self) -> &'static str {
        match self {
            Self::Malformed => "protocol_malformed",
            Self::Server => "protocol_server_error",
            Self::TooLarge => "output_too_large",
            Self::Incomplete => "protocol_incomplete",
        }
    }
}

/// 输出文本的上限（字符）：远大于任何档位的输出上限，只防失控。
pub(crate) const OUTPUT_MAX_CHARS: usize = 256 * 1024;

/// 流式响应的增量解析器：按到达的字节喂进来，最后 [`StreamParser::finish`]。
pub(crate) struct StreamParser {
    protocol: LlmProtocol,
    pending: Vec<u8>,
    /// 第一个非空字节不是 SSE 的字段名时按“整体是一个 JSON”处理。
    whole: Option<Vec<u8>>,
    decided: bool,
    completion: Completion,
    error: Option<ProtocolError>,
}

impl StreamParser {
    pub(crate) fn new(protocol: LlmProtocol) -> Self {
        Self {
            protocol,
            pending: Vec::new(),
            whole: None,
            decided: false,
            completion: Completion::default(),
            error: None,
        }
    }

    /// 是否已收到生成增量（排除角色、保活帧、用量信息）。
    pub(crate) fn has_delta(&self) -> bool {
        self.completion.reasoning || !self.completion.text.is_empty()
    }

    /// 喂一段字节。出错后再喂不再处理。
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Result<(), ProtocolError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        if !self.decided {
            let first = bytes.iter().find(|byte| !byte.is_ascii_whitespace());
            match first {
                None => return Ok(()),
                Some(b'{') => {
                    self.decided = true;
                    self.whole = Some(Vec::new());
                }
                Some(_) => self.decided = true,
            }
        }
        if let Some(whole) = &mut self.whole {
            if whole.len() + bytes.len() > OUTPUT_MAX_CHARS * 4 {
                return self.fail(ProtocolError::TooLarge);
            }
            whole.extend_from_slice(bytes);
            return Ok(());
        }
        self.pending.extend_from_slice(bytes);
        while let Some(position) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=position).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if let Some(data) = line.strip_prefix("data:") {
                self.data(data.trim_start())?;
            }
        }
        if self.pending.len() > OUTPUT_MAX_CHARS {
            return self.fail(ProtocolError::TooLarge);
        }
        Ok(())
    }

    fn fail(&mut self, error: ProtocolError) -> Result<(), ProtocolError> {
        self.error = Some(error);
        Err(error)
    }

    fn push_text(&mut self, text: &str) -> Result<(), ProtocolError> {
        if self.completion.text.len() + text.len() > OUTPUT_MAX_CHARS {
            return self.fail(ProtocolError::TooLarge);
        }
        self.completion.text.push_str(text);
        Ok(())
    }

    fn data(&mut self, data: &str) -> Result<(), ProtocolError> {
        if data == "[DONE]" {
            return Ok(());
        }
        if data.is_empty() {
            return Ok(());
        }
        let Ok(event) = serde_json::from_str::<Value>(data) else {
            return self.fail(ProtocolError::Malformed);
        };
        if event.get("error").is_some()
            || event.get("type").and_then(Value::as_str) == Some("error")
        {
            return self.fail(ProtocolError::Server);
        }
        match self.protocol {
            LlmProtocol::Openai => self.openai_chunk(&event),
            LlmProtocol::Anthropic => self.anthropic_event(&event),
        }
    }

    fn openai_chunk(&mut self, event: &Value) -> Result<(), ProtocolError> {
        if let Some(choice) = event
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|c| c.first())
        {
            self.completion.reasoning |= openai_reasoning(choice.get("delta"));
            if let Some(text) = choice.pointer("/delta/content").and_then(Value::as_str) {
                self.push_text(text)?;
            }
            if choice.get("finish_reason").and_then(Value::as_str) == Some("length") {
                self.completion.truncated = true;
            }
        }
        self.usage(event.get("usage"), "prompt_tokens", "completion_tokens");
        self.timings(event.get("timings"));
        Ok(())
    }

    fn anthropic_event(&mut self, event: &Value) -> Result<(), ProtocolError> {
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                self.usage(
                    event.pointer("/message/usage"),
                    "input_tokens",
                    "output_tokens",
                );
            }
            Some("content_block_start") => {
                self.completion.reasoning |= matches!(
                    event.pointer("/content_block/type").and_then(Value::as_str),
                    Some("thinking" | "redacted_thinking")
                );
            }
            Some("content_block_delta") => {
                let delta = event.get("delta");
                self.completion.reasoning |=
                    event.pointer("/delta/type").and_then(Value::as_str) == Some("thinking_delta");
                let text = match delta.and_then(|d| d.get("type")).and_then(Value::as_str) {
                    Some("input_json_delta") => delta.and_then(|d| d.get("partial_json")),
                    Some("text_delta") => delta.and_then(|d| d.get("text")),
                    _ => None,
                };
                if let Some(text) = text.and_then(Value::as_str) {
                    self.push_text(text)?;
                }
            }
            Some("message_delta") => {
                if event.pointer("/delta/stop_reason").and_then(Value::as_str) == Some("max_tokens")
                {
                    self.completion.truncated = true;
                }
                self.usage(event.get("usage"), "input_tokens", "output_tokens");
                self.timings(event.get("timings"));
            }
            _ => {}
        }
        Ok(())
    }

    fn usage(&mut self, usage: Option<&Value>, prompt: &str, output: &str) {
        let Some(usage) = usage else { return };
        if let Some(count) = usage.get(prompt).and_then(Value::as_u64)
            && count > 0
        {
            self.completion.prompt_tokens = Some(count);
        }
        if let Some(count) = usage.get(output).and_then(Value::as_u64)
            && (1..=4_000_000).contains(&count)
        {
            self.completion.output_tokens = Some(count);
        }
    }

    fn timings(&mut self, timings: Option<&Value>) {
        let Some(timings) = timings else { return };
        if let Some(rate) = timings.get("prompt_per_second").and_then(Value::as_f64)
            && rate.is_finite()
            && rate > 0.0
        {
            self.completion.prompt_tps = Some(rate);
        }
        if let Some(rate) = timings.get("predicted_per_second").and_then(Value::as_f64)
            && rate.is_finite()
            && rate > 0.0
        {
            self.completion.generate_tps = Some(rate);
        }
        if self.completion.prompt_tokens.is_none() {
            self.completion.prompt_tokens = timings.get("prompt_n").and_then(Value::as_u64);
        }
        if self.completion.output_tokens.is_none() {
            self.completion.output_tokens = timings
                .get("predicted_n")
                .and_then(Value::as_u64)
                .filter(|n| (1..=4_000_000).contains(n));
        }
    }

    /// 结束：返回拼出的结果。
    pub(crate) fn finish(mut self) -> Result<Completion, ProtocolError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        if let Some(whole) = self.whole.take() {
            return self.whole_json(&whole);
        }
        // 最后一行可能没有换行。
        if !self.pending.is_empty() {
            let rest = std::mem::take(&mut self.pending);
            let line = String::from_utf8_lossy(&rest).into_owned();
            if let Some(data) = line.trim_end().strip_prefix("data:") {
                self.data(data.trim_start())?;
            }
        }
        if !self.has_delta() && !self.completion.truncated {
            return Err(ProtocolError::Incomplete);
        }
        Ok(self.completion)
    }

    /// 服务端没有按流返回：整个响应是一个 JSON。
    fn whole_json(mut self, bytes: &[u8]) -> Result<Completion, ProtocolError> {
        let value: Value = serde_json::from_slice(bytes).map_err(|_| ProtocolError::Malformed)?;
        if value.get("error").is_some()
            || value.get("type").and_then(Value::as_str) == Some("error")
        {
            return Err(ProtocolError::Server);
        }
        match self.protocol {
            LlmProtocol::Openai => {
                let choice = value.pointer("/choices/0");
                self.completion.reasoning |=
                    openai_reasoning(choice.and_then(|c| c.get("message")));
                let text = choice
                    .and_then(|c| c.pointer("/message/content"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.push_text(text)?;
                if choice
                    .and_then(|c| c.get("finish_reason"))
                    .and_then(Value::as_str)
                    == Some("length")
                {
                    self.completion.truncated = true;
                }
                self.usage(value.get("usage"), "prompt_tokens", "completion_tokens");
            }
            LlmProtocol::Anthropic => {
                for block in value
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    match block.get("type").and_then(Value::as_str) {
                        Some("thinking" | "redacted_thinking") => self.completion.reasoning = true,
                        Some("tool_use") => {
                            let input =
                                block.get("input").map(Value::to_string).unwrap_or_default();
                            self.push_text(&input)?;
                        }
                        Some("text") => {
                            let text = block
                                .get("text")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            self.push_text(text)?;
                        }
                        _ => {}
                    }
                }
                if value.get("stop_reason").and_then(Value::as_str) == Some("max_tokens") {
                    self.completion.truncated = true;
                }
                self.usage(value.get("usage"), "input_tokens", "output_tokens");
            }
        }
        self.timings(value.get("timings"));
        Ok(self.completion)
    }
}

fn openai_reasoning(message: Option<&Value>) -> bool {
    ["reasoning_content", "reasoning"].into_iter().any(|key| {
        message
            .and_then(|m| m.get(key))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    })
}

/// 从模型输出里取出 JSON 值。`strict_parse` 方式下模型可能在 JSON 外面包一层代码围栏，去掉它；其余多余的文字一律不容忍。
pub(crate) fn parse_output(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    let inner = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|rest| rest.strip_suffix("```"))
        .map_or(trimmed, str::trim);
    serde_json::from_str(inner).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> Value {
        json!({"type": "object"})
    }

    fn prompt(schema: &Value) -> Prompt<'_> {
        Prompt {
            system: "sys",
            user: "user",
            schema,
            schema_name: "result",
            max_tokens: 64,
        }
    }

    #[test]
    fn llm_001_openai_request_shape() {
        let schema = schema();
        let request = build(
            LlmProtocol::Openai,
            "m",
            Thinking::Template,
            StructuredMode::JsonSchema,
            Some("sk-test"),
            &prompt(&schema),
        );
        assert_eq!(request.path, "/chat/completions");
        assert!(request.headers.contains(&(
            "Authorization",
            Zeroizing::new("Bearer sk-test".to_string())
        )));
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["response_format"]["type"], "json_schema");
        assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!(body["stream"], true);
        assert!(!String::from_utf8_lossy(&request.body).contains("sk-test"));
    }

    #[test]
    fn llm_001_anthropic_request_shape_and_online_omits_template_kwargs() {
        let schema = schema();
        let request = build(
            LlmProtocol::Anthropic,
            "m",
            Thinking::Omit,
            StructuredMode::ToolSchema,
            Some("key"),
            &prompt(&schema),
        );
        assert_eq!(request.path, "/v1/messages");
        assert!(
            request
                .headers
                .contains(&("x-api-key", Zeroizing::new("key".to_string())))
        );
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["tool_choice"]["name"], "result");
        assert!(body.get("chat_template_kwargs").is_none());
    }

    #[test]
    fn llm_003_openai_stream_is_assembled() {
        let mut parser = StreamParser::new(LlmProtocol::Openai);
        let stream = "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"a\\\"\"}}]}\n\n\
                      data: {\"choices\":[{\"delta\":{\"content\":\":1}\"},\"finish_reason\":\"stop\"}]}\n\n\
                      data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":4},\
                      \"timings\":{\"prompt_per_second\":40.5,\"predicted_per_second\":8.25}}\n\n\
                      data: [DONE]\n\n";
        for piece in stream.as_bytes().chunks(7) {
            parser.feed(piece).unwrap();
        }
        let completion = parser.finish().unwrap();
        assert_eq!(completion.text, "{\"a\":1}");
        assert_eq!(completion.prompt_tokens, Some(10));
        assert_eq!(completion.output_tokens, Some(4));
        assert_eq!(completion.generate_tps, Some(8.25));
        assert!(!completion.truncated);
    }

    #[test]
    fn llm_003_anthropic_tool_stream_is_assembled() {
        let mut parser = StreamParser::new(LlmProtocol::Anthropic);
        let stream = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":12}}}\n\n\
            event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"x\\\":\"}}\n\n\
            event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"2}\"}}\n\n\
            event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"},\"usage\":{\"output_tokens\":3}}\n\n\
            event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        parser.feed(stream.as_bytes()).unwrap();
        let completion = parser.finish().unwrap();
        assert_eq!(completion.text, "{\"x\":2}");
        assert_eq!(completion.prompt_tokens, Some(12));
        assert_eq!(completion.output_tokens, Some(3));
        assert!(completion.truncated);
    }

    #[test]
    fn llm_003_non_streaming_and_error_responses() {
        let mut parser = StreamParser::new(LlmProtocol::Openai);
        parser
            .feed(br#"{"choices":[{"message":{"content":"{}"},"finish_reason":"stop"}]}"#)
            .unwrap();
        assert_eq!(parser.finish().unwrap().text, "{}");

        let mut parser = StreamParser::new(LlmProtocol::Openai);
        assert_eq!(
            parser.feed(b"data: {\"error\":{\"message\":\"x\"}}\n\n"),
            Err(ProtocolError::Server)
        );
        let mut parser = StreamParser::new(LlmProtocol::Openai);
        assert_eq!(
            parser.feed(b"data: {not json\n\n"),
            Err(ProtocolError::Malformed)
        );
        let parser = StreamParser::new(LlmProtocol::Anthropic);
        assert_eq!(parser.finish().unwrap_err(), ProtocolError::Incomplete);
    }

    #[test]
    fn llm_003_output_fences_are_tolerated_but_prose_is_not() {
        assert_eq!(
            parse_output("```json\n{\"a\":1}\n```"),
            Some(json!({"a": 1}))
        );
        assert_eq!(parse_output(" {\"a\":1} "), Some(json!({"a": 1})));
        assert_eq!(parse_output("好的：{\"a\":1}"), None);
    }
}
