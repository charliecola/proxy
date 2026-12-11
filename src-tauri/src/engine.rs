use crate::{
    config::{Profile, Settings, DEFAULT_PORT},
    convert,
    probe_template::{ProbeInfo, Templates},
    prompt_updates::OfficialCatalog,
    prompts::Catalog,
    speed::{ReplyMeter, SpeedBook, SpeedSnapshot},
};
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    Router,
};
use eventsource_stream::Eventsource;
use futures_util::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    convert::Infallible,
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, sync::Mutex as AsyncMutex, task::JoinHandle};
use tokio_util::sync::CancellationToken;

pub const CODEX_UA: &str =
    "Codex Desktop/0.173.0-alpha.4.1 (Windows 10.0.26300; x86_64) dumb (Codex Desktop; 26.1123.92249)";
// Captured from the installed desktop engine against a loopback receiver.
// These are defaults for other clients; native Codex headers always win.
const CODEX_HEADERS: [(&str, &str); 3] = [
    ("user-agent", CODEX_UA),
    ("originator", "Codex Desktop"),
    ("accept-encoding", "zstd,gzip"),
];
pub(crate) const OBSERVED_HEADERS: [&str; 14] = [
    "user-agent",
    "originator",
    "accept",
    "accept-encoding",
    "content-type",
    "session-id",
    "thread-id",
    "x-client-request-id",
    "x-codex-beta-features",
    "x-codex-turn-metadata",
    "x-codex-window-id",
    "x-codex-installation-id",
    "x-openai-internal-codex-responses-lite",
    "x-codex-app-version",
];
const BODY_LIMIT: usize = 16 * 1024 * 1024;
const LOG_LIMIT: usize = 600;
type Sink = Arc<dyn Fn(Value) + Send + Sync>;

pub fn header_preset() -> Vec<Value> {
    CODEX_HEADERS
        .into_iter()
        .map(|(name, value)| json!({"name": name, "value": value}))
        .collect()
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub id: u64,
    pub time: String,
    pub level: String,
    pub message: String,
    pub detail: Option<Value>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub running: bool,
    pub active: u64,
    pub total: u64,
    pub revision: u64,
    pub connections: Vec<Connection>,
    pub port: u16,
    pub local: String,
    pub lan: Vec<String>,
    pub model: String,
    pub profile_id: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    id: u64,
    client: String,
    method: String,
    path: String,
    profile_name: String,
    model: Option<String>,
    started_at: i64,
    phase: &'static str,
    #[serde(skip)]
    stream: bool,
}

#[derive(Default)]
struct Requests {
    total: u64,
    revision: u64,
    connections: BTreeMap<u64, Connection>,
}

#[derive(Clone)]
struct Route {
    profile: Profile,
    client: reqwest::Client,
    cancel: CancellationToken,
    prompts: Arc<Catalog>,
}
#[derive(Clone)]
struct Live {
    route: Route,
    port: u16,
    lan: bool,
}
struct Server {
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

pub struct Engine {
    prompt_catalog: OfficialCatalog,
    probe_templates: Templates,
    live: RwLock<Option<Live>>,
    server: AsyncMutex<Option<Server>>,
    mutation: AsyncMutex<()>,
    running: AtomicBool,
    requests: Mutex<Requests>,
    serial: AtomicU64,
    logs: Mutex<VecDeque<LogEntry>>,
    speeds: SpeedBook,
    sink: RwLock<Sink>,
}

impl Engine {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            prompt_catalog: OfficialCatalog::load(),
            probe_templates: Templates::load(),
            live: RwLock::new(None),
            server: AsyncMutex::new(None),
            mutation: AsyncMutex::new(()),
            running: AtomicBool::new(false),
            requests: Mutex::new(Requests::default()),
            serial: AtomicU64::new(0),
            logs: Mutex::new(VecDeque::new()),
            speeds: SpeedBook::default(),
            sink: RwLock::new(Arc::new(|_| {})),
        })
    }
    pub async fn refresh_prompts(&self) {
        match self.prompt_catalog.refresh().await {
            Ok(message) => self.log("info", message, None),
            Err(reason) => self.log(
                "info",
                format!("Codex 提示词未更新，继续使用现有模板：{reason}"),
                None,
            ),
        }
    }
    pub fn set_sink(&self, sink: Sink) {
        *self.sink.write().unwrap() = sink;
    }
    pub fn emit(&self, value: Value) {
        (self.sink.read().unwrap())(value);
    }
    pub fn log(&self, level: &str, message: impl Into<String>, detail: Option<Value>) {
        let entry = LogEntry {
            id: self.serial.fetch_add(1, Ordering::Relaxed),
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            level: level.into(),
            message: message.into(),
            detail,
        };
        {
            let mut logs = self.logs.lock().unwrap();
            if logs.len() >= LOG_LIMIT {
                logs.pop_front();
            }
            logs.push_back(entry.clone());
        }
        self.emit(json!({"kind":"log","entry":entry}));
    }
    pub fn logs(&self) -> Vec<LogEntry> {
        self.logs.lock().unwrap().iter().cloned().collect()
    }
    pub fn profile_speed(&self, profile_id: &str) -> Option<SpeedSnapshot> {
        self.speeds.snapshot(profile_id)
    }
    fn reply_meter(self: &Arc<Self>, profile_id: &str, started: Instant) -> ReplyMeter {
        let engine = self.clone();
        let id = profile_id.to_owned();
        ReplyMeter::new(started, move |sample| {
            engine.speeds.record(&id, sample);
            engine.emit(json!({"kind":"speedRecorded","profileId":id}));
        })
    }
    pub fn clear_logs(&self) {
        self.logs.lock().unwrap().clear();
        self.emit(json!({"kind":"logsCleared"}));
    }
    pub fn status(&self) -> Status {
        let live = self.live.read().unwrap();
        let port = live.as_ref().map(|x| x.port).unwrap_or(DEFAULT_PORT);
        let lan = if live.as_ref().is_some_and(|x| x.lan) {
            lan_addresses(port)
        } else {
            vec![]
        };
        let requests = self.requests.lock().unwrap();
        Status {
            running: self.running.load(Ordering::Relaxed),
            active: requests.connections.len() as u64,
            total: requests.total,
            revision: requests.revision,
            connections: requests.connections.values().cloned().collect(),
            port,
            local: format!("http://127.0.0.1:{port}/v1"),
            lan,
            model: live
                .as_ref()
                .map(|x| x.route.profile.model.clone())
                .unwrap_or_default(),
            profile_id: live
                .as_ref()
                .map(|x| x.route.profile.id.clone())
                .unwrap_or_default(),
        }
    }
    fn emit_status(&self) {
        self.emit(json!({"kind":"status","status":self.status()}));
    }
    fn emit_metrics(&self, requests: &Requests) {
        self.emit(json!({
            "kind": "metrics", "revision": requests.revision,
            "active": requests.connections.len(), "total": requests.total,
            "connections": requests.connections.values().collect::<Vec<_>>()
        }));
    }
    fn update_connection(&self, id: u64, update: impl FnOnce(&mut Connection)) {
        let mut requests = self.requests.lock().unwrap();
        if let Some(connection) = requests.connections.get_mut(&id) {
            update(connection);
            requests.revision += 1;
            self.emit_metrics(&requests);
        }
    }
    pub async fn start(self: &Arc<Self>, settings: &Settings) -> Result<Status, String> {
        let _guard = self.mutation.lock().await;
        settings.validate()?;
        let profile = settings.selected()?;
        let client = client(&profile)?;
        let prompts = if profile.protocol == "responses"
            || profile.force_model && profile.sync_model_prompt
        {
            Arc::new(
                tokio::task::spawn_blocking(Catalog::local)
                    .await
                    .map_err(|_| "读取模型模板时任务中断。")?,
            )
        } else {
            Arc::default()
        };
        let previous = self.live.read().unwrap().clone();
        if self.running.load(Ordering::Relaxed)
            && previous
                .as_ref()
                .is_some_and(|x| x.port == settings.port && x.lan == settings.lan)
        {
            let cancel = previous.unwrap().route.cancel;
            *self.live.write().unwrap() = Some(Live {
                route: Route {
                    profile,
                    client,
                    cancel,
                    prompts,
                },
                port: settings.port,
                lan: settings.lan,
            });
            self.log("success", "配置已应用，新请求使用当前设置。", None);
            self.emit_status();
            return Ok(self.status());
        }
        if !self.requests.lock().unwrap().connections.is_empty() {
            return Err("仍有请求正在回答，请结束后再更换监听地址。".into());
        }
        let address = format!(
            "{}:{}",
            if settings.lan { "0.0.0.0" } else { "127.0.0.1" },
            settings.port
        );
        let rebind = self.running.load(Ordering::Relaxed)
            && previous.as_ref().is_some_and(|x| x.port == settings.port);
        if rebind {
            if let Some(server) = self.server.lock().await.take() {
                server.cancel.cancel();
                server.task.abort();
                let _ = server.task.await;
            }
            self.running.store(false, Ordering::Relaxed);
            *self.live.write().unwrap() = None;
        }
        let listener = match self
            .bind_listener(&address, settings.port, settings.lan)
            .await
        {
            Ok(listener) => listener,
            Err(error) => {
                if rebind {
                    if let Some(mut old) = previous {
                        let old_address = format!(
                            "{}:{}",
                            if old.lan { "0.0.0.0" } else { "127.0.0.1" },
                            old.port
                        );
                        if let Ok(listener) = TcpListener::bind(&old_address).await {
                            old.route.cancel = CancellationToken::new();
                            self.launch(listener, old).await;
                            self.log("info", "监听设置应用失败，已恢复原监听地址。", None);
                        }
                    }
                    self.emit_status();
                }
                return Err(error);
            }
        };
        if let Some(previous) = self.server.lock().await.take() {
            previous.cancel.cancel();
            previous.task.abort();
            let _ = previous.task.await;
        }
        let live = Live {
            route: Route {
                profile,
                client,
                cancel: CancellationToken::new(),
                prompts,
            },
            port: settings.port,
            lan: settings.lan,
        };
        self.launch(listener, live).await;
        self.log("success", format!("代理已启动 · {address}"), None);
        self.emit_status();
        Ok(self.status())
    }
    async fn bind_listener(
        self: &Arc<Self>,
        address: &str,
        port: u16,
        lan: bool,
    ) -> Result<TcpListener, String> {
        let error = match TcpListener::bind(address).await {
            Ok(listener) => return Ok(listener),
            Err(error) => error,
        };
        #[cfg(windows)]
        if matches!(
            error.kind(),
            std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied
        ) {
            let engine = self.clone();
            let released = tokio::task::spawn_blocking(move || {
                crate::port::release(port, lan, |message| engine.log("info", message, None))
            })
            .await
            .map_err(|error| format!("释放端口 {port} 失败：{error}"))?
            .map_err(|error| format!("监听 {address} 失败：{error}"))?;
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match TcpListener::bind(address).await {
                    Ok(listener) => return Ok(listener),
                    Err(error) => {
                        if Instant::now() >= deadline
                            || !matches!(
                                error.kind(),
                                std::io::ErrorKind::AddrInUse
                                    | std::io::ErrorKind::PermissionDenied
                            )
                        {
                            let reason = if released == 0 {
                                "未找到可释放的监听进程，端口可能被系统保留"
                            } else {
                                "占用进程已结束，但端口仍不可用"
                            };
                            return Err(format!("监听 {address} 失败：{reason}。{error}"));
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        Err(format!("监听 {address} 失败：{error}"))
    }
    async fn launch(self: &Arc<Self>, listener: TcpListener, live: Live) {
        let cancel = live.route.cancel.clone();
        *self.live.write().unwrap() = Some(live);
        let router = Router::new().fallback(relay).with_state(self.clone());
        let shutdown = cancel.clone();
        let engine = self.clone();
        let task = tokio::spawn(async move {
            if let Err(error) = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
            {
                engine.log("error", format!("监听服务异常：{error}"), None);
                engine.running.store(false, Ordering::Relaxed);
                engine.emit_status();
            }
        });
        *self.server.lock().await = Some(Server { cancel, task });
        self.running.store(true, Ordering::Relaxed);
    }
    pub async fn stop(self: &Arc<Self>) -> Status {
        let _guard = self.mutation.lock().await;
        if let Some(server) = self.server.lock().await.take() {
            server.cancel.cancel();
            let mut task = server.task;
            if tokio::time::timeout(Duration::from_secs(3), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
                self.log("info", "监听器已关闭，正在释放连接。", None);
            }
        }
        self.running.store(false, Ordering::Relaxed);
        *self.live.write().unwrap() = None;
        self.log("info", "代理已停止。", None);
        self.emit_status();
        self.status()
    }
    pub async fn models(&self, profile: &Profile) -> Result<Vec<String>, String> {
        profile.validate()?;
        let response = client(profile)?
            .get(profile.endpoint("/models"))
            .headers(upstream_headers(profile, &HeaderMap::new())?)
            .timeout(Duration::from_secs(25))
            .send()
            .await
            .map_err(network_error)?;
        let status = response.status();
        let bytes = limited_body(response, 4 * 1024 * 1024).await?;
        if !status.is_success() {
            return Err(upstream_error(status.as_u16(), &bytes));
        }
        let body: Value =
            serde_json::from_slice(&bytes).map_err(|_| "模型接口没有返回有效 JSON。")?;
        let data = body["data"]
            .as_array()
            .ok_or("模型接口没有返回 data 数组。")?;
        let mut models: Vec<String> = data
            .iter()
            .filter_map(|x| x["id"].as_str())
            .filter(|x| x.len() <= 256)
            .map(str::to_owned)
            .collect();
        models.sort();
        models.dedup();
        self.log(
            "success",
            format!("已拉取 {} 个远端模型。", models.len()),
            None,
        );
        Ok(models)
    }
    pub async fn ip(&self, profile: &Profile) -> Result<String, String> {
        profile.validate()?;
        let response = client(profile)?
            .get("https://api.ipify.org?format=json")
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(network_error)?;
        if !response.status().is_success() {
            return Err(format!("出口查询返回 HTTP {}", response.status()));
        }
        let bytes = limited_body(response, 4096).await?;
        let body: Value = serde_json::from_slice(&bytes).map_err(|_| "出口 IP 返回格式无效。")?;
        let value = body["ip"].as_str().ok_or("出口查询没有返回 ip 字段。")?;
        value
            .parse::<std::net::IpAddr>()
            .map_err(|_| "出口 IP 格式无效。")?;
        Ok(value.into())
    }
    pub async fn probe(
        self: &Arc<Self>,
        profile: Profile,
        id: String,
        prompt: String,
    ) -> Result<Value, String> {
        profile.validate()?;
        if prompt.trim().is_empty() || prompt.chars().count() > 2000 {
            return Err("测试问题不能为空，且不能超过 2000 字。".into());
        }
        let responses = profile.protocol == "responses";
        let request = if responses {
            self.probe_templates.request(&prompt)?
        } else {
            let body = json!({"model":profile.model,"stream":true,"messages":[{"role":"user","content":prompt}]});
            Request::post("/v1/chat/completions")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .map_err(|_| "无法创建测试请求。")?
        };
        // The bundled request and model catalog work without a local Codex installation.
        let route = Route {
            client: client(&profile)?,
            profile,
            cancel: CancellationToken::new(),
            prompts: Arc::default(),
        };
        let began = Instant::now();
        self.log(
            "info",
            format!(
                "测试「{}」· {}：{prompt}",
                route.profile.name, route.profile.model
            ),
            None,
        );
        let result = tokio::time::timeout(Duration::from_secs(240), async {
            let response = forward(self.clone(), route, Origin::Probe(id.clone()), request)
                .await
                .map_err(|(_, message)| message)?;
            let status = response.status();
            if !status.is_success() {
                let body = to_bytes(response.into_body(), 1024 * 1024)
                    .await
                    .unwrap_or_default();
                return Err(upstream_error(status.as_u16(), &body));
            }
            let mut events = response.into_body().into_data_stream().eventsource();
            let mut done = false;
            let mut finish = false;
            let mut first_ms: Option<u128> = None;
            let mut chars = 0;
            while let Some(item) = events.next().await {
                let event = item.map_err(|e| format!("流式解析失败：{e}"))?;
                if event.data == "[DONE]" {
                    done = true;
                    break;
                }
                let value: Value =
                    serde_json::from_str(&event.data).map_err(|_| "流式数据不是有效 JSON。")?;
                if let Some(error) = convert::event_error(&value) {
                    return Err(error);
                }
                if let Some(error) = value.get("error") {
                    return Err(error["message"].as_str().unwrap_or("上游返回错误。").into());
                }
                if responses && value["type"] == "response.incomplete" {
                    return Err(format!(
                        "上游回复未完成：{}",
                        value
                            .pointer("/response/incomplete_details/reason")
                            .and_then(Value::as_str)
                            .unwrap_or("未说明原因")
                    ));
                }
                let text = if responses {
                    matches!(
                        value["type"].as_str(),
                        Some("response.output_text.delta" | "response.refusal.delta")
                    )
                    .then(|| value["delta"].as_str())
                    .flatten()
                } else {
                    value
                        .pointer("/choices/0/delta/content")
                        .and_then(Value::as_str)
                };
                if let Some(text) = text {
                    if !text.is_empty() {
                        if first_ms.is_none() && !text.trim().is_empty() {
                            first_ms = Some(began.elapsed().as_millis());
                        }
                        chars += text.chars().count();
                        self.emit(json!({"kind":"probe","id":id,"phase":"delta","text":text}));
                    }
                }
                if responses && value["type"] == "response.completed" {
                    if value
                        .pointer("/response/status")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s != "completed")
                    {
                        return Err("上游未返回成功完成状态。".into());
                    }
                    if first_ms.is_none() {
                        if value
                            .pointer("/response/output")
                            .and_then(Value::as_array)
                            .is_some_and(|items| {
                                items.iter().any(|item| item["type"] == "function_call")
                            })
                        {
                            return Err(
                                "上游返回了工具调用，没有测试正文；连通性测试不执行工具。".into()
                            );
                        }
                        let completion = convert::completion(&value["response"]);
                        for text in [
                            completion.pointer("/choices/0/message/content"),
                            completion.pointer("/choices/0/message/refusal"),
                        ]
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        {
                            first_ms.get_or_insert_with(|| began.elapsed().as_millis());
                            chars += text.chars().count();
                            self.emit(json!({"kind":"probe","id":id,"phase":"delta","text":text}));
                        }
                    }
                    done = true;
                    finish = true;
                    break;
                }
                if value
                    .pointer("/choices/0/finish_reason")
                    .is_some_and(|x| !x.is_null())
                {
                    finish = true;
                }
            }
            if !done || !finish || first_ms.is_none() {
                return Err("未收到完整正文和流式结束标记。".into());
            }
            Ok(json!({"firstMs":first_ms,"elapsedMs":began.elapsed().as_millis(),"chars":chars}))
        })
        .await
        .unwrap_or_else(|_| Err("流式测试超时（240 秒）。".into()));
        match &result {
            Ok(metrics) => {
                self.log("success", "流式测试完成，已收到完整结束标记。", None);
                self.emit(json!({"kind":"probe","id":id,"phase":"complete","metrics":metrics}));
            }
            Err(error) => {
                self.log("error", format!("流式测试失败：{error}"), None);
                self.emit(json!({"kind":"probe","id":id,"phase":"error","text":error}));
            }
        }
        result
    }
}

fn client(profile: &Profile) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(25))
        .read_timeout(Duration::from_secs(180))
        .pool_idle_timeout(Duration::from_secs(90))
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none());
    if !profile.proxy_url.is_empty() {
        builder = builder
            .proxy(reqwest::Proxy::all(&profile.proxy_url).map_err(|_| "出站代理地址无效。")?);
    }
    builder
        .build()
        .map_err(|e| format!("初始化网络连接失败：{e}"))
}

fn network_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "连接超时，或上游连续 180 秒没有返回数据。".into()
    } else if error.is_connect() {
        "无法连接远端，请检查地址、网络和出站代理。".into()
    } else {
        "网络连接中断，请查看上游返回后重试。".into()
    }
}

fn blocked(name: &str) -> bool {
    [
        "host",
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "proxy-connection",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "authorization",
        "x-api-key",
        "x-goog-api-key",
        "content-length",
        "cookie",
        "set-cookie",
        "forwarded",
        "x-proxy-probe-id",
    ]
    .contains(&name)
        || name.starts_with("x-forwarded-")
}

fn is_codex_request(headers: &HeaderMap) -> bool {
    headers.get("originator").and_then(|v| v.to_str().ok()) == Some("Codex Desktop")
        || headers
            .get("user-agent")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("Codex Desktop/"))
}

fn upstream_headers(profile: &Profile, original: &HeaderMap) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    let named: Vec<_> = original
        .get("connection")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(',')
        .map(|x| x.trim().to_ascii_lowercase())
        .collect();
    for (name, value) in original {
        if !blocked(name.as_str()) && !named.iter().any(|x| x == name.as_str()) {
            headers.append(name, value.clone());
        }
    }
    if !profile.api_key.is_empty() {
        headers.insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {}", profile.api_key))
                .map_err(|_| "密钥格式无效。")?,
        );
    }
    if !is_codex_request(original) {
        for (name, value) in CODEX_HEADERS {
            headers.insert(
                HeaderName::from_static(name),
                HeaderValue::from_static(value),
            );
        }
    }
    Ok(headers)
}

fn updated_turn_metadata(
    raw: &str,
    model: Option<&Value>,
    reasoning: Option<&Value>,
) -> Option<String> {
    let mut metadata: Value = serde_json::from_str(raw).ok()?;
    let object = metadata.as_object_mut()?;
    let mut changed = false;
    for (key, value) in [("model", model), ("reasoning_effort", reasoning)] {
        if let (Some(current), Some(value)) = (object.get_mut(key), value) {
            if current != value {
                *current = value.clone();
                changed = true;
            }
        }
    }
    changed.then(|| metadata.to_string())
}

fn sync_turn_metadata(
    headers: &mut HeaderMap,
    payload: &mut Value,
    original_model: &Value,
    original_reasoning: &Value,
) {
    let model = payload["model"].clone();
    let reasoning = payload["reasoning"]["effort"].clone();
    let model = (model != *original_model).then_some(&model);
    let reasoning = (reasoning != *original_reasoning).then_some(&reasoning);
    if model.is_none() && reasoning.is_none() {
        return;
    }
    const KEY: &str = "x-codex-turn-metadata";
    if let Some(value) = headers
        .get(KEY)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| updated_turn_metadata(v, model, reasoning))
        .and_then(|v| HeaderValue::from_str(&v).ok())
    {
        headers.insert(KEY, value);
    }
    if let Some(value) = payload.pointer_mut("/client_metadata/x-codex-turn-metadata") {
        if let Some(updated) = value
            .as_str()
            .and_then(|v| updated_turn_metadata(v, model, reasoning))
        {
            *value = Value::String(updated);
        }
    }
}

fn lan_addresses(port: u16) -> Vec<String> {
    let mut addresses: Vec<String> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| {
            if let std::net::IpAddr::V4(ip) = item.ip() {
                if !ip.is_loopback()
                    && !ip.is_link_local()
                    && !(ip.octets()[0] == 198 && [18, 19].contains(&ip.octets()[1]))
                {
                    return Some(format!("http://{ip}:{port}/v1"));
                }
            }
            None
        })
        .collect();
    addresses.sort();
    addresses.dedup();
    addresses
}

enum Origin {
    Client(SocketAddr),
    Probe(String),
}

struct ActiveRequest {
    engine: Arc<Engine>,
    id: Option<u64>,
    label: String,
    began: Instant,
}
impl ActiveRequest {
    fn new(
        engine: Arc<Engine>,
        origin: &Origin,
        method: &Method,
        path: &str,
        profile: &Profile,
    ) -> Self {
        let began = Instant::now();
        let Origin::Client(peer) = origin else {
            return Self {
                engine,
                id: None,
                label: format!("测试「{}」", profile.name),
                began,
            };
        };
        let id = {
            let mut requests = engine.requests.lock().unwrap();
            requests.total += 1;
            let id = requests.total;
            requests.connections.insert(
                id,
                Connection {
                    id,
                    client: peer.to_string(),
                    method: method.to_string(),
                    path: path.into(),
                    profile_name: profile.name.clone(),
                    model: None,
                    started_at: chrono::Utc::now().timestamp_millis(),
                    phase: "receiving",
                    stream: false,
                },
            );
            requests.revision += 1;
            engine.emit_metrics(&requests);
            id
        };
        Self {
            engine,
            id: Some(id),
            label: format!("#{id}"),
            began,
        }
    }
    fn waiting(&self, model: Option<&str>, stream: bool) {
        let Some(id) = self.id else { return };
        self.engine.update_connection(id, |connection| {
            connection.model = model.map(str::to_owned);
            connection.stream = stream;
            connection.phase = "waiting";
        });
    }
}
impl Drop for ActiveRequest {
    fn drop(&mut self) {
        let Some(id) = self.id else { return };
        {
            let mut requests = self.engine.requests.lock().unwrap();
            requests.connections.remove(&id);
            requests.revision += 1;
            self.engine.emit_metrics(&requests);
        }
        self.engine.log(
            "info",
            format!("#{} 连接结束 · {} ms", id, self.began.elapsed().as_millis()),
            None,
        );
    }
}

fn error_response(status: u16, message: impl Into<String>) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
        axum::Json(json!({"error":{"message":message.into()}})),
    )
        .into_response()
}

async fn relay(
    State(engine): State<Arc<Engine>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let route = engine
        .live
        .read()
        .unwrap()
        .as_ref()
        .map(|live| live.route.clone());
    let Some(route) = route else {
        return error_response(503, "代理未启动。");
    };
    match forward(engine, route, Origin::Client(peer), request).await {
        Ok(response) => response,
        Err((status, error)) => error_response(status, error),
    }
}

async fn forward(
    engine: Arc<Engine>,
    live: Route,
    origin: Origin,
    request: Request,
) -> Result<Response, (u16, String)> {
    let path = request.uri().path().to_owned();
    let expected = match path.as_str() {
        "/v1/models" => Method::GET,
        "/v1/responses" | "/v1/chat/completions" => Method::POST,
        _ => return Err((404, format!("不支持的接口：{path}"))),
    };
    if request.method() != expected {
        return Err((405, "请求方法不支持。".into()));
    }
    if request.headers().contains_key("origin") {
        return Err((403, "请通过 API 客户端访问代理。".into()));
    }
    if path == "/v1/responses" && live.profile.protocol == "chat" {
        return Err((
            400,
            "当前上游使用 Chat Completions，请调用 /v1/chat/completions。".into(),
        ));
    }
    let guard = ActiveRequest::new(engine.clone(), &origin, &expected, &path, &live.profile);
    let (parts, body) = request.into_parts();
    let probe_info = parts
        .extensions
        .get::<ProbeInfo>()
        .map(|info| info.0.clone());
    let probe = match origin {
        Origin::Probe(id) => Some(id),
        Origin::Client(_) => None,
    };
    let mut endpoint = path.trim_start_matches("/v1").to_owned();
    let mut headers = upstream_headers(&live.profile, &parts.headers).map_err(|e| (400, e))?;
    let mut payload = Value::Null;
    let mut outgoing_body = None;
    let mut original_model = Value::Null;
    let mut original_reasoning = Value::Null;
    let mut prompt_sync = None;
    let mut converted = false;
    let mut stream = false;
    let mut include_usage = false;
    if expected == Method::POST {
        let bytes = to_bytes(body, BODY_LIMIT)
            .await
            .map_err(|_| (413, "请求正文超过 16 MiB 或连接中断。".into()))?;
        payload = serde_json::from_slice(&bytes)
            .map_err(|_| (400, "请求正文必须是有效 JSON。".into()))?;
        if !payload.is_object() {
            return Err((400, "请求正文必须是 JSON 对象。".into()));
        }
        let original_payload = payload.clone();
        original_model = payload["model"].clone();
        original_reasoning = if path.ends_with("responses") {
            payload["reasoning"]["effort"].clone()
        } else {
            payload["reasoning_effort"].clone()
        };
        // A probe always tests the selected model, even when client traffic follows its own model.
        if live.profile.force_model || probe.is_some() || payload["model"].is_null() {
            if live.profile.force_model || probe.is_some() {
                prompt_sync = Some(match original_model.as_str() {
                    _ if !live.profile.sync_model_prompt => "同步已关闭".to_owned(),
                    None | Some("") => "保留原文：客户端未指定模型".to_owned(),
                    Some(source) if source == live.profile.model => "模型未切换".to_owned(),
                    Some(source) => live.prompts.rewrite(
                        &engine.prompt_catalog,
                        source,
                        &live.profile.model,
                        path == "/v1/responses",
                        &mut payload,
                    ),
                });
            }
            payload["model"] = json!(live.profile.model);
        }
        stream = payload["stream"].as_bool() == Some(true);
        include_usage = payload["stream_options"]["include_usage"].as_bool() == Some(true);
        if path.ends_with("chat/completions") && live.profile.protocol == "responses" {
            payload = convert::chat_request(&payload).map_err(|e| (400, e))?;
            converted = true;
            endpoint = "/responses".into();
        }
        if live.profile.reasoning != "follow" {
            if live.profile.protocol == "responses" {
                if !payload["reasoning"].is_object() {
                    payload["reasoning"] = json!({});
                }
                payload["reasoning"]["effort"] = json!(live.profile.reasoning);
            } else {
                payload["reasoning_effort"] = json!(live.profile.reasoning);
            }
        }
        if path == "/v1/responses" {
            sync_turn_metadata(
                &mut headers,
                &mut payload,
                &original_model,
                &original_reasoning,
            );
        }
        if converted || !headers.contains_key("content-type") {
            headers.insert("content-type", HeaderValue::from_static("application/json"));
        }
        if converted {
            headers.insert("accept", HeaderValue::from_static("text/event-stream"));
        }
        outgoing_body = Some(if payload == original_payload {
            bytes
        } else {
            Bytes::from(payload.to_string())
        });
    }
    let changes: Vec<Value> = OBSERVED_HEADERS.into_iter().filter(|name| {
        parts.headers.contains_key(*name) || headers.contains_key(*name)
    }).map(|name| {
        let before = parts.headers.get(name).and_then(|x|x.to_str().ok());
        json!({"name":name,"before":before,"after":headers.get(name).and_then(|x|x.to_str().ok())})
    }).collect();
    let mut target = url::Url::parse(&live.profile.endpoint(&endpoint))
        .map_err(|_| (400, "目标地址无效。".into()))?;
    target.set_query(parts.uri.query());
    let detail = json!({"profileId":live.profile.id,"path":path,"target":target.as_str(),"headers":changes,"model":{"before":original_model,"after":payload["model"]},"promptSync":prompt_sync,
        "reasoning":{"before":original_reasoning,"after":if live.profile.protocol == "responses" {payload["reasoning"]["effort"].clone()}else{payload["reasoning_effort"].clone()}},"converted":converted});
    engine.log(
        "info",
        format!("{} {} {}", guard.label, expected, path),
        Some(detail.clone()),
    );
    if let Some(id) = &probe {
        engine.emit(json!({"kind":"probe","id":id,"phase":"request","text":serde_json::to_string_pretty(&json!({"template":probe_info,"rewrite":detail,"body":payload})).unwrap_or_default()}));
    }
    let mut outgoing = live
        .client
        .request(expected, target.as_str())
        .headers(headers);
    if let Some(body) = outgoing_body {
        outgoing = outgoing.body(body);
    }
    guard.waiting(
        payload["model"].as_str(),
        payload["stream"] == true && (!converted || stream),
    );
    if converted && stream {
        return Ok(converted_stream(
            outgoing,
            live,
            engine,
            probe,
            guard,
            payload["model"].as_str().unwrap_or("").to_owned(),
            include_usage,
        ));
    }
    let upstream_started = Instant::now();
    let response = tokio::select! {
        _ = live.cancel.cancelled() => return Err((503,"代理已停止。".into())),
        response = outgoing.send() => response.map_err(|e|(502,network_error(e)))?
    };
    let status = response.status();
    let response_headers = response.headers().clone();
    engine.log(
        if status.is_success() {
            "success"
        } else {
            "error"
        },
        format!(
            "{} 上游 HTTP {} · {} ms",
            guard.label,
            status.as_u16(),
            guard.began.elapsed().as_millis()
        ),
        None,
    );
    emit_response_headers(&engine, &probe, status.as_u16(), &response_headers);
    if converted && status.is_success() {
        let events = raw_stream(response, engine.clone(), probe.clone(), guard.id).eventsource();
        futures_util::pin_mut!(events);
        let mut meter = engine.reply_meter(&live.profile.id, upstream_started);
        let mut completed = None;
        loop {
            let next = tokio::select! { _ = live.cancel.cancelled() => return Err((503,"代理已停止。".into())), next = events.next() => next };
            let Some(item) = next else { break };
            let event = item.map_err(|e| (502, format!("上游流式响应异常：{e}")))?;
            if event.data == "[DONE]" {
                continue;
            }
            let value: Value = serde_json::from_str(&event.data)
                .map_err(|_| (502, "上游流式数据不是 JSON。".into()))?;
            if let Some(error) = convert::event_error(&value) {
                return Err((502, error));
            }
            meter.observe(&value);
            if value["type"] == "response.completed" || value["type"] == "response.incomplete" {
                completed = Some(value["response"].clone());
                break;
            }
        }
        let completed = completed.ok_or((502, "上游在完整响应前中断。".into()))?;
        drop(guard);
        return Ok(axum::Json(convert::completion(&completed)).into_response());
    }
    let mut builder = Response::builder().status(status);
    for (name, value) in &response_headers {
        if !blocked(name.as_str()) {
            builder = builder.header(name, value);
        }
    }
    let observer = (status.is_success() && !payload.is_null()).then(|| {
        let content_type = response_headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(';').next())
            .map(str::trim);
        let is_sse = match content_type {
            Some(s) if s.eq_ignore_ascii_case("text/event-stream") => true,
            Some(s) if s.eq_ignore_ascii_case("application/json") => false,
            _ => payload["stream"] == true,
        };
        engine
            .reply_meter(&live.profile.id, upstream_started)
            .passthrough(is_sse)
    });
    let source = raw_stream(response, engine, probe, guard.id);
    let stream = async_stream::stream! {
        let _guard = guard; futures_util::pin_mut!(source);
        let mut observer = observer;
        loop {
            let next = tokio::select! { _ = live.cancel.cancelled() => break, next = source.next() => next };
            match next {
                Some(Ok(bytes)) => {
                    if let Some(observer) = &mut observer { observer.feed(&bytes); }
                    yield Ok(bytes)
                }
                Some(Err(error)) => { yield Err(error); break }
                None => {
                    if let Some(observer) = observer { observer.eof(); }
                    break
                }
            }
        }
    };
    builder
        .body(Body::from_stream(stream))
        .map_err(|_| (500, "无法创建代理响应。".into()))
}

fn converted_stream(
    outgoing: reqwest::RequestBuilder,
    live: Route,
    engine: Arc<Engine>,
    probe: Option<String>,
    guard: ActiveRequest,
    model: String,
    include_usage: bool,
) -> Response {
    let events = async_stream::stream! {
        let _guard = guard;
        let upstream_started = Instant::now();
        let response = tokio::select! {
            _ = live.cancel.cancelled() => { yield Ok::<Event,Infallible>(sse_error("代理已停止。")); return; },
            value = outgoing.send() => match value { Ok(response) => response, Err(error) => { yield Ok(sse_error(&network_error(error))); return; } }
        };
        let status = response.status(); emit_response_headers(&engine,&probe,status.as_u16(),response.headers());
        engine.log(if status.is_success(){"success"}else{"error"},format!("{} 上游 HTTP {}",_guard.label,status.as_u16()),None);
        if !status.is_success() {
            let source = raw_stream(response,engine.clone(),probe.clone(),_guard.id); futures_util::pin_mut!(source);
            let mut bytes = Vec::new();
            while let Some(chunk) = source.next().await { if let Ok(chunk)=chunk { if bytes.len()+chunk.len()>65536 {break;} bytes.extend_from_slice(&chunk); } else {break;} }
            yield Ok(sse_error(&upstream_error(status.as_u16(),&bytes))); return;
        }
        let source = raw_stream(response,engine.clone(),probe,_guard.id).eventsource(); futures_util::pin_mut!(source);
        let mut converter = convert::ChatStream::new(&model,include_usage);
        let mut meter = engine.reply_meter(&live.profile.id, upstream_started);
        loop {
            let next = tokio::select! { _ = live.cancel.cancelled() => { yield Ok(sse_error("代理已停止。")); return; }, next = source.next() => next };
            let Some(item) = next else { break };
            let event = match item { Ok(value)=>value,Err(_)=>{yield Ok(sse_error("上游流式连接中断。"));return;} };
            if event.data == "[DONE]" { continue; }
            let value: Value = match serde_json::from_str(&event.data) { Ok(value)=>value,Err(_)=>{yield Ok(sse_error("上游返回无效的流式 JSON。"));return;} };
            match converter.consume(&value) {
                Ok(chunks) => {
                    meter.observe(&value);
                    for chunk in chunks { yield Ok(Event::default().data(chunk)); }
                }
                Err(error) => { yield Ok(sse_error(&error)); return; }
            }
            if converter.completed { engine.log("success",format!("{} 流式输出完整结束",_guard.label),None); return; }
        }
        if !converter.completed { yield Ok(sse_error("上游在完整响应前中断。")); }
    };
    Sse::new(events)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(5))
                .text("keep-alive"),
        )
        .into_response()
}

fn sse_error(message: &str) -> Event {
    Event::default().data(json!({"error":{"type":"upstream_error","message":message}}).to_string())
}

fn emit_response_headers(
    engine: &Engine,
    probe: &Option<String>,
    status: u16,
    headers: &HeaderMap,
) {
    if let Some(id) = probe {
        let text = headers
            .iter()
            .filter(|(name, _)| !blocked(name.as_str()))
            .map(|(name, value)| format!("{name}: {}", value.to_str().unwrap_or("")))
            .collect::<Vec<_>>()
            .join("\r\n");
        engine.emit(json!({"kind":"probe","id":id,"phase":"raw","text":format!("HTTP {status}\r\n{text}\r\n\r\n")}));
    }
}

fn raw_stream(
    response: reqwest::Response,
    engine: Arc<Engine>,
    probe: Option<String>,
    request_id: Option<u64>,
) -> impl Stream<Item = Result<Bytes, reqwest::Error>> + Send {
    async_stream::stream! {
        let success = response.status().is_success();
        let source = response.bytes_stream(); futures_util::pin_mut!(source);
        let mut received = false;
        let mut captured = 0usize; let mut pending = Vec::new(); let mut truncated = false;
        while let Some(item) = source.next().await {
            if !received && item.as_ref().is_ok_and(|bytes| !bytes.is_empty()) {
                received = true;
                if let Some(id) = request_id { engine.update_connection(id, |connection| {
                    connection.phase = if success && connection.stream { "streaming" } else { "responding" };
                }); }
            }
            if let (Some(id), Ok(bytes)) = (&probe,&item) {
                if !truncated {
                    let keep = bytes.len().min((1024usize*1024).saturating_sub(captured)); captured+=keep; pending.extend_from_slice(&bytes[..keep]);
                    let valid = match std::str::from_utf8(&pending) { Ok(_)=>pending.len(), Err(error)=>error.valid_up_to() };
                    if valid>0 { let text=String::from_utf8_lossy(&pending[..valid]).into_owned(); pending.drain(..valid); engine.emit(json!({"kind":"probe","id":id,"phase":"raw","text":text})); }
                    if keep<bytes.len() { truncated=true; pending.clear(); engine.emit(json!({"kind":"probe","id":id,"phase":"raw","text":"\n[原始响应已达到 1 MiB，后续内容继续正常转发。]"})); }
                }
            }
            yield item;
        }
        if !pending.is_empty() { if let Some(id)=&probe {engine.emit(json!({"kind":"probe","id":id,"phase":"raw","text":String::from_utf8_lossy(&pending)}));} }
    }
}

async fn limited_body(response: reqwest::Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut source = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = source.next().await {
        let chunk = chunk.map_err(network_error)?;
        if bytes.len() + chunk.len() > limit {
            return Err("远端返回超过允许大小。".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn upstream_error(status: u16, bytes: &[u8]) -> String {
    let message = serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .or_else(|| value.get("message"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    match message {
        Some(message) => format!("上游 HTTP {status}：{message}"),
        None => format!("上游返回 HTTP {status}，请查看原始响应。"),
    }
}
