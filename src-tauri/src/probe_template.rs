use axum::{
    body::Body,
    extract::Request,
    http::{HeaderName, HeaderValue},
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

// Sanitized desktop request: no credentials, conversations or personal identifiers.
const BUNDLED: &str = include_str!("../resources/codex-request-template.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Template {
    captured_at: String,
    headers: BTreeMap<String, String>,
    body: Value,
    omitted_fields: Vec<String>,
}

#[derive(Clone)]
pub struct ProbeInfo(pub Value);

pub struct Templates {
    bundled: Template,
    installation_id: String,
}

impl Templates {
    pub fn load() -> Self {
        Self {
            bundled: serde_json::from_str(BUNDLED).expect("invalid bundled Codex request template"),
            installation_id: uuid::Uuid::new_v4().to_string(),
        }
    }

    pub fn request(&self, prompt: &str) -> Result<Request, String> {
        // Every probe uses the bundled template, independent of client traffic.
        let template = &self.bundled;
        let mut body = template.body.clone();
        let mut headers = template.headers.clone();
        let fresh = Fresh::new(&self.installation_id);
        for (key, value) in &mut headers {
            if key == "x-codex-turn-metadata" {
                *value = fresh.metadata(value)?;
            } else if let Some(replacement) = fresh.value(key) {
                *value = replacement.as_str().unwrap_or("").into();
            }
        }
        if let Some(metadata) = body["client_metadata"].as_object_mut() {
            fresh.fields(metadata);
            if let Some(value) = metadata.get_mut("x-codex-turn-metadata") {
                if let Some(raw) = value.as_str() {
                    *value = json!(fresh.metadata(raw)?);
                }
            }
        }
        if !body["prompt_cache_key"].is_null() {
            body["prompt_cache_key"] = json!(fresh.thread);
        }
        let input = body["input"]
            .as_array_mut()
            .ok_or("Codex 测试模板的 input 无效。")?;
        for item in input.iter_mut() {
            let prefix = if item["type"] == "additional_tools" {
                "at"
            } else {
                "msg"
            };
            item["id"] = json!(format!("{prefix}_{}", uuid::Uuid::new_v4()));
        }
        input.push(
            json!({"type":"message","id":format!("msg_{}",uuid::Uuid::new_v4()),
            "role":"user","content":[{"type":"input_text","text":prompt}]}),
        );
        body["stream"] = json!(true);
        body["store"] = json!(false);
        // A connectivity probe has no tool executor and must finish in one request.
        body["tool_choice"] = json!("none");
        let header_changes: Vec<_> = headers.iter().filter(|(name, value)| template.headers.get(*name) != Some(value))
            .map(|(name, value)| json!({"name":name,"before":template.headers.get(name),"after":value})).collect();
        let info = ProbeInfo(json!({
            "source":"bundledCodex",
            "sourceLabel":"软件内置 Codex 模板",
            "capturedAt":template.captured_at,
            "sourceModel":template.body["model"], "omittedFields":template.omitted_fields,
            "input":"使用官方 Codex 模型提示词；移除本机工具声明并追加测试问题",
            "identifiers":"本次测试重新生成会话、轮次、请求与消息标识，并同步正文元数据",
            "headers":header_changes,
            "toolChoice":{"before":template.body["tool_choice"],"after":"none","reason":"连通性测试不执行工具"},
            "store":{"before":template.body["store"],"after":false}
        }));
        let mut request = Request::post("/v1/responses")
            .body(Body::from(body.to_string()))
            .map_err(|e| e.to_string())?;
        for (name, value) in headers {
            request.headers_mut().insert(
                HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| "内置模板的请求头名称无效。")?,
                HeaderValue::from_str(&value).map_err(|_| "内置模板的请求头值无效。")?,
            );
        }
        request
            .headers_mut()
            .insert("accept", HeaderValue::from_static("text/event-stream"));
        request.extensions_mut().insert(info);
        Ok(request)
    }
}

struct Fresh {
    installation: String,
    thread: String,
    turn: String,
    context: String,
    request: String,
    started_at: i64,
}

impl Fresh {
    fn new(installation: &str) -> Self {
        let id = || uuid::Uuid::new_v4().to_string();
        Self {
            installation: installation.to_owned(),
            thread: id(),
            turn: id(),
            context: id(),
            request: id(),
            started_at: chrono::Utc::now().timestamp_millis(),
        }
    }
    fn value(&self, name: &str) -> Option<Value> {
        match name {
            "installation_id" | "x-codex-installation-id" => Some(json!(self.installation)),
            "session-id" | "thread-id" | "session_id" | "thread_id" => Some(json!(self.thread)),
            "turn_id" | "root_turn_id" => Some(json!(self.turn)),
            "context_window_id" => Some(json!(self.context)),
            "window_id" | "x-codex-window-id" => Some(json!(format!("{}:1", self.thread))),
            "window_number" => Some(json!(1)),
            "x-client-request-id" => Some(json!(self.request)),
            "turn_started_at_unix_ms" => Some(json!(self.started_at)),
            "history_initialization" => Some(json!("new")),
            _ => None,
        }
    }
    fn fields(&self, object: &mut Map<String, Value>) {
        object.remove("forked_from_thread_id");
        object.remove("forked_from_ordinal_exclusive");
        for (key, value) in object {
            if let Some(fresh) = self.value(key) {
                *value = fresh;
            }
        }
    }
    fn metadata(&self, raw: &str) -> Result<String, String> {
        let mut metadata: Value =
            serde_json::from_str(raw).map_err(|_| "内置模板的 Codex 轮次信息不是有效 JSON。")?;
        let object = metadata
            .as_object_mut()
            .ok_or("内置模板的 Codex 轮次信息不是对象。")?;
        self.fields(object);
        Ok(metadata.to_string())
    }
}
