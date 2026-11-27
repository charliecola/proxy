use serde_json::{json, Map, Value};
use std::collections::HashMap;

pub fn chat_request(chat: &Value) -> Result<Value, String> {
    let messages = chat["messages"]
        .as_array()
        .filter(|m| !m.is_empty())
        .ok_or("messages 必须是非空数组。")?;
    if !chat["n"].is_null() && chat["n"] != 1 {
        return Err("Responses 上游只支持 n=1。".into());
    }
    let mut input = vec![];
    for message in messages {
        let role = message["role"].as_str().ok_or("消息缺少 role。")?;
        if role == "tool" {
            let id = message["tool_call_id"]
                .as_str()
                .ok_or("工具返回缺少 tool_call_id。")?;
            let output = if let Some(text) = message["content"].as_str() {
                text.to_owned()
            } else if let Some(parts) = message["content"].as_array() {
                let mut text = String::new();
                for part in parts {
                    text.push_str(
                        part["text"]
                            .as_str()
                            .filter(|_| part["type"] == "text")
                            .ok_or("工具返回只支持文本。")?,
                    );
                }
                text
            } else {
                return Err("工具返回只支持文本。".into());
            };
            input.push(json!({"type":"function_call_output","call_id":id,"output":output}));
            continue;
        }
        if !["system", "developer", "user", "assistant"].contains(&role) {
            return Err(format!("不支持的消息角色：{role}"));
        }
        if !message["content"].is_null()
            || message["tool_calls"]
                .as_array()
                .is_none_or(|calls| calls.is_empty())
        {
            let content = match &message["content"] {
                Value::Null => json!(""),
                Value::String(text) => json!(text),
                Value::Array(parts) => {
                    let mut result = vec![];
                    for part in parts {
                        match part["type"].as_str() {
                            Some("text") if part["text"].is_string() => {
                                result.push(json!({"type": if role == "assistant" { "output_text" } else { "input_text" }, "text":part["text"]}));
                            }
                            Some("image_url")
                                if part["image_url"]["url"].is_string() && role != "assistant" =>
                            {
                                let mut image = json!({"type":"input_image","image_url":part["image_url"]["url"]});
                                if !part["image_url"]["detail"].is_null() {
                                    image["detail"] = part["image_url"]["detail"].clone();
                                }
                                result.push(image);
                            }
                            _ => return Err("不支持的消息内容类型。".into()),
                        }
                    }
                    json!(result)
                }
                _ => return Err("消息正文必须是字符串或内容数组。".into()),
            };
            input.push(json!({"role":role,"content":content}));
        }
        if let Some(calls) = message["tool_calls"].as_array() {
            for call in calls {
                if role != "assistant"
                    || call["type"] != "function"
                    || !call["function"]["name"].is_string()
                {
                    return Err("只支持 assistant 的 function 工具调用。".into());
                }
                input.push(json!({"type":"function_call","call_id":call["id"],"name":call["function"]["name"],"arguments":call["function"]["arguments"]}));
            }
        }
    }
    let shared = [
        "temperature",
        "top_p",
        "parallel_tool_calls",
        "metadata",
        "user",
        "service_tier",
        "safety_identifier",
        "prompt_cache_key",
    ];
    let mapped = [
        "model",
        "messages",
        "stream",
        "stream_options",
        "store",
        "max_tokens",
        "max_completion_tokens",
        "tools",
        "tool_choice",
        "response_format",
        "reasoning_effort",
        "verbosity",
        "n",
        "frequency_penalty",
        "presence_penalty",
        "logprobs",
    ];
    for key in chat.as_object().ok_or("请求必须是 JSON 对象。")?.keys() {
        if !shared.contains(&key.as_str()) && !mapped.contains(&key.as_str()) {
            return Err(format!("Responses 转换暂不支持参数：{key}"));
        }
    }
    for key in ["frequency_penalty", "presence_penalty"] {
        if !chat[key].is_null() && chat[key].as_f64() != Some(0.0) {
            return Err(format!("Responses 上游不支持 {key}"));
        }
    }
    if chat["logprobs"].as_bool() == Some(true) {
        return Err("暂不支持 logprobs 转换。".into());
    }
    let mut payload = json!({"model":chat["model"],"input":input,"stream":true,"store":chat.get("store").cloned().unwrap_or(json!(false))});
    for key in shared {
        if let Some(value) = chat.get(key) {
            payload[key] = value.clone();
        }
    }
    if let Some(value) = chat
        .get("max_completion_tokens")
        .or_else(|| chat.get("max_tokens"))
    {
        payload["max_output_tokens"] = value.clone();
    }
    if let Some(value) = chat.get("reasoning_effort") {
        payload["reasoning"] = json!({"effort":value});
    }
    if let Some(value) = chat.get("verbosity") {
        payload["text"] = json!({"verbosity":value});
    }
    if let Some(tools) = chat.get("tools") {
        let mut result = vec![];
        for tool in tools.as_array().ok_or("tools 必须为数组。")? {
            if tool["type"] != "function" || !tool["function"]["name"].is_string() {
                return Err("只支持 function 工具。".into());
            }
            let mut item = tool["function"].clone();
            item["type"] = json!("function");
            result.push(item);
        }
        payload["tools"] = json!(result);
    }
    if let Some(choice) = chat.get("tool_choice") {
        payload["tool_choice"] = if choice.is_string() {
            choice.clone()
        } else {
            if !choice["function"]["name"].is_string() {
                return Err("tool_choice 格式无效。".into());
            }
            json!({"type":"function","name":choice["function"]["name"]})
        };
    }
    if let Some(format) = chat.get("response_format") {
        let value = if format["type"] == "json_schema" {
            let mut result = format["json_schema"].clone();
            if !result.is_object() {
                return Err("json_schema 格式无效。".into());
            }
            result["type"] = json!("json_schema");
            result
        } else {
            format.clone()
        };
        if payload["text"].is_null() {
            payload["text"] = json!({});
        }
        payload["text"]["format"] = value;
    }
    Ok(payload)
}

pub fn event_error(event: &Value) -> Option<String> {
    if event["type"] == "error" || event["type"] == "response.failed" {
        Some(
            event
                .pointer("/response/error/message")
                .or_else(|| event.pointer("/error/message"))
                .or_else(|| event.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("上游返回错误。")
                .into(),
        )
    } else {
        None
    }
}

pub fn usage(response: &Value) -> Value {
    if response["usage"].is_null() {
        return Value::Null;
    }
    let value = &response["usage"];
    let mut result = json!({"prompt_tokens":value["input_tokens"],"completion_tokens":value["output_tokens"],"total_tokens":value["total_tokens"]});
    if let Some(cached) = value.pointer("/input_tokens_details/cached_tokens") {
        result["prompt_tokens_details"] = json!({"cached_tokens":cached});
    }
    if let Some(reasoning) = value.pointer("/output_tokens_details/reasoning_tokens") {
        result["completion_tokens_details"] = json!({"reasoning_tokens":reasoning});
    }
    result
}

pub fn finish_reason(response: &Value) -> &str {
    if response["status"] == "incomplete" {
        return if response["incomplete_details"]["reason"] == "content_filter" {
            "content_filter"
        } else {
            "length"
        };
    }
    if response["output"]
        .as_array()
        .is_some_and(|output| output.iter().any(|item| item["type"] == "function_call"))
    {
        "tool_calls"
    } else {
        "stop"
    }
}

pub fn completion(response: &Value) -> Value {
    let mut text = String::new();
    let mut refusal = String::new();
    let mut calls = vec![];
    for item in response["output"].as_array().into_iter().flatten() {
        if item["type"] == "message" {
            for part in item["content"].as_array().into_iter().flatten() {
                if part["type"] == "output_text" {
                    text.push_str(part["text"].as_str().unwrap_or(""));
                }
                if part["type"] == "refusal" {
                    refusal.push_str(part["refusal"].as_str().unwrap_or(""));
                }
            }
        }
        if item["type"] == "function_call" {
            calls.push(json!({"id":item["call_id"],"type":"function","function":{"name":item["name"],"arguments":item["arguments"]}}));
        }
    }
    let mut message = json!({"role":"assistant","content":if text.is_empty() && (!calls.is_empty() || !refusal.is_empty()) { Value::Null } else { json!(text) }});
    if !refusal.is_empty() {
        message["refusal"] = json!(refusal);
    }
    if !calls.is_empty() {
        message["tool_calls"] = json!(calls);
    }
    json!({"id":response["id"],"object":"chat.completion","created":response["created_at"],"model":response["model"],
        "choices":[{"index":0,"message":message,"finish_reason":finish_reason(response),"logprobs":null}],"usage":usage(response)})
}

pub struct ChatStream {
    metadata: Map<String, Value>,
    calls: HashMap<String, usize>,
    started: bool,
    pub completed: bool,
    include_usage: bool,
}

impl ChatStream {
    pub fn new(model: &str, include_usage: bool) -> Self {
        Self { metadata: json!({"id":format!("chatcmpl-{}",uuid::Uuid::new_v4()),"object":"chat.completion.chunk",
            "created":chrono::Utc::now().timestamp(),"model":model}).as_object().unwrap().clone(),
            calls: HashMap::new(), started: false, completed: false, include_usage }
    }
    fn chunk(&self, delta: Value, finish: Option<&str>) -> String {
        let mut value = Value::Object(self.metadata.clone());
        value["choices"] =
            json!([{"index":0,"delta":delta,"finish_reason":finish,"logprobs":null}]);
        value.to_string()
    }
    pub fn consume(&mut self, event: &Value) -> Result<Vec<String>, String> {
        if let Some(error) = event_error(event) {
            return Err(error);
        }
        let kind = event["type"].as_str().unwrap_or("");
        if kind == "response.created" {
            for (target, source) in [("id", "id"), ("created", "created_at"), ("model", "model")] {
                if let Some(value) = event["response"].get(source) {
                    self.metadata.insert(target.into(), value.clone());
                }
            }
        }
        let visible = matches!(
            kind,
            "response.output_text.delta"
                | "response.refusal.delta"
                | "response.completed"
                | "response.incomplete"
        ) || kind == "response.output_item.added"
            && event["item"]["type"] == "function_call";
        let mut chunks = vec![];
        if visible && !self.started {
            self.started = true;
            chunks.push(self.chunk(json!({"role":"assistant","content":""}), None));
        }
        match kind {
            "response.output_text.delta" => {
                chunks.push(self.chunk(json!({"content":event["delta"]}), None))
            }
            "response.refusal.delta" => {
                chunks.push(self.chunk(json!({"refusal":event["delta"]}), None))
            }
            "response.output_item.added" if event["item"]["type"] == "function_call" => {
                let item = &event["item"];
                let index = self.calls.len();
                let id = item["id"].as_str().ok_or("工具调用缺少 id。")?;
                self.calls.insert(id.into(), index);
                chunks.push(self.chunk(json!({"tool_calls":[{"index":index,"id":item["call_id"],"type":"function","function":{"name":item["name"],"arguments":item.get("arguments").cloned().unwrap_or(json!(""))}}]}),None));
            }
            "response.function_call_arguments.delta" => {
                let index = self
                    .calls
                    .get(event["item_id"].as_str().unwrap_or(""))
                    .ok_or("未收到工具声明就收到了工具参数。")?;
                chunks.push(self.chunk(
                    json!({"tool_calls":[{"index":index,"function":{"arguments":event["delta"]}}]}),
                    None,
                ));
            }
            "response.completed" | "response.incomplete" => {
                self.completed = true;
                chunks.push(self.chunk(json!({}), Some(finish_reason(&event["response"]))));
                if self.include_usage {
                    let mut value = Value::Object(self.metadata.clone());
                    value["choices"] = json!([]);
                    value["usage"] = usage(&event["response"]);
                    chunks.push(value.to_string());
                }
                chunks.push("[DONE]".into());
            }
            _ => {}
        }
        Ok(chunks)
    }
}
