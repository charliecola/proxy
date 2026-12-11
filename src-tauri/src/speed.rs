use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
    time::Instant,
};

const REPLY_LIMIT: usize = 60;
const PROFILE_LIMIT: usize = 128;
const EVENT_LIMIT: usize = 1024 * 1024;
const JSON_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplySpeed {
    chars: u64,
    first_ms: f64,
    elapsed_ms: f64,
    chars_per_second: f64,
    completed_at: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedSnapshot {
    total: u64,
    samples: Vec<ReplySpeed>,
    average_first_ms: f64,
    average: f64,
}

#[derive(Default)]
struct History {
    total: u64,
    samples: VecDeque<ReplySpeed>,
}

#[derive(Default)]
pub struct SpeedBook(Mutex<HashMap<String, History>>);

impl SpeedBook {
    pub fn record(&self, id: &str, sample: ReplySpeed) {
        let mut histories = self.0.lock().unwrap();
        if histories.len() >= PROFILE_LIMIT && !histories.contains_key(id) {
            let oldest = histories
                .iter()
                .min_by_key(|(_, h)| h.samples.back().map(|s| s.completed_at))
                .map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                histories.remove(&oldest);
            }
        }
        let history = histories.entry(id.to_owned()).or_default();
        history.total += 1;
        if history.samples.len() == REPLY_LIMIT {
            history.samples.pop_front();
        }
        history.samples.push_back(sample);
    }

    pub fn snapshot(&self, id: &str) -> Option<SpeedSnapshot> {
        let histories = self.0.lock().unwrap();
        let history = histories.get(id)?;
        Some(SpeedSnapshot {
            total: history.total,
            average_first_ms: history.samples.iter().map(|s| s.first_ms).sum::<f64>()
                / history.samples.len() as f64,
            average: history
                .samples
                .iter()
                .map(|s| s.chars_per_second)
                .sum::<f64>()
                / history.samples.len() as f64,
            samples: history.samples.iter().cloned().collect(),
        })
    }
}

pub struct ReplyMeter {
    started: Instant,
    chars: u64,
    first_ms: Option<f64>,
    chat_finished: bool,
    record: Option<Box<dyn FnOnce(ReplySpeed) + Send>>,
}

impl ReplyMeter {
    pub fn new(started: Instant, record: impl FnOnce(ReplySpeed) + Send + 'static) -> Self {
        Self {
            started,
            chars: 0,
            first_ms: None,
            chat_finished: false,
            record: Some(Box::new(record)),
        }
    }

    fn observe_text(&mut self, value: &Value) {
        let Some(text) = value.as_str() else { return };
        if self.first_ms.is_none() && !text.trim().is_empty() {
            self.first_ms = Some(self.started.elapsed().as_secs_f64() * 1000.0);
        }
        self.chars += text.chars().count() as u64;
    }

    fn observe_response(&mut self, response: &Value) {
        for item in response["output"].as_array().into_iter().flatten() {
            if item["type"] != "message" {
                continue;
            }
            for part in item["content"].as_array().into_iter().flatten() {
                match part["type"].as_str() {
                    Some("output_text") => self.observe_text(&part["text"]),
                    Some("refusal") => self.observe_text(&part["refusal"]),
                    _ => {}
                }
            }
        }
    }

    fn observe_chat_text(&mut self, message: &Value) {
        self.observe_text(&message["content"]);
        self.observe_text(&message["refusal"]);
    }

    pub fn observe(&mut self, event: &Value) {
        if self.record.is_none() {
            return;
        }
        if !event["error"].is_null() {
            self.record = None;
            return;
        }
        match event["type"].as_str() {
            Some("response.output_text.delta" | "response.refusal.delta") => {
                self.observe_text(&event["delta"])
            }
            Some("response.completed") => {
                let response = &event["response"];
                if !response["error"].is_null()
                    || response["status"]
                        .as_str()
                        .is_some_and(|s| s != "completed")
                {
                    self.record = None;
                    return;
                }
                // Some providers send the text only in the final response. It is not another delta.
                if self.first_ms.is_none() {
                    self.chars = 0;
                    self.observe_response(response);
                }
                self.complete();
            }
            Some("response.failed" | "response.incomplete" | "response.cancelled" | "error") => {
                self.record = None
            }
            _ => {
                for choice in event["choices"].as_array().into_iter().flatten() {
                    self.observe_chat_text(&choice["delta"]);
                    self.chat_finished |= choice["finish_reason"].is_string();
                }
            }
        }
    }

    fn complete(&mut self) {
        let Some(record) = self.record.take() else {
            return;
        };
        let Some(first_ms) = self.first_ms else {
            return;
        };
        let seconds = self.started.elapsed().as_secs_f64();
        if self.chars > 0 && seconds > 0.0 {
            record(ReplySpeed {
                chars: self.chars,
                first_ms,
                elapsed_ms: seconds * 1000.0,
                chars_per_second: self.chars as f64 / seconds,
                completed_at: chrono::Utc::now().timestamp_millis(),
            });
        }
    }

    pub fn passthrough(self, stream: bool) -> BodyObserver {
        if stream {
            BodyObserver::Sse(SseObserver {
                meter: self,
                frame: Vec::new(),
                line_used: false,
                skip_lf: false,
                oversized: false,
            })
        } else {
            BodyObserver::Json {
                meter: self,
                bytes: Vec::new(),
            }
        }
    }
}

pub enum BodyObserver {
    Sse(SseObserver),
    Json { meter: ReplyMeter, bytes: Vec<u8> },
}
impl BodyObserver {
    pub fn feed(&mut self, chunk: &[u8]) {
        match self {
            Self::Sse(observer) => observer.feed(chunk),
            Self::Json { meter, bytes } if meter.record.is_some() => {
                if bytes.len().saturating_add(chunk.len()) <= JSON_LIMIT {
                    bytes.extend_from_slice(chunk);
                } else {
                    meter.record = None;
                    *bytes = Vec::new();
                }
            }
            _ => {}
        }
    }

    // Called only on clean EOF. A cancelled or broken transport drops its unfinished meter.
    pub fn eof(self) {
        if let Self::Json { mut meter, bytes } = self {
            if meter.record.is_none() {
                return;
            }
            let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                return;
            };
            if !value["error"].is_null() {
                return;
            }
            if let Some(choices) = value["choices"].as_array() {
                for choice in choices {
                    meter.observe_chat_text(&choice["message"]);
                }
            } else if value["status"] == "completed" {
                meter.observe_response(&value);
            }
            meter.complete();
        }
    }
}

// Observe frames without re-encoding or delaying any bytes sent to a native client.
pub struct SseObserver {
    meter: ReplyMeter,
    frame: Vec<u8>,
    line_used: bool,
    skip_lf: bool,
    oversized: bool,
}

impl SseObserver {
    pub fn feed(&mut self, chunk: &[u8]) {
        for part in chunk.split_inclusive(|c| matches!(c, b'\r' | b'\n')) {
            if self.meter.record.is_none() {
                break;
            }
            if std::mem::take(&mut self.skip_lf) && part == b"\n" {
                continue;
            }
            let newline = matches!(part.last(), Some(b'\r' | b'\n'));
            let text = &part[..part.len() - usize::from(newline)];
            self.line_used |= !text.is_empty();
            if self.frame.len() + text.len() + 1 > EVENT_LIMIT {
                self.oversized = true;
            }
            if !self.oversized {
                self.frame.extend_from_slice(text);
            }
            if newline {
                self.skip_lf = part.last() == Some(&b'\r');
                if std::mem::take(&mut self.line_used) {
                    if !self.oversized {
                        self.frame.push(b'\n');
                    }
                } else {
                    if self.oversized {
                        self.meter.record = None;
                    } else {
                        self.dispatch();
                    }
                    self.frame.clear();
                    self.oversized = false;
                }
            }
        }
    }
    fn dispatch(&mut self) {
        let frame = self
            .frame
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(&self.frame);
        let mut lines = frame.split(|c| *c == b'\n').filter_map(|line| {
            let data = line.strip_prefix(b"data:")?;
            Some(data.strip_prefix(b" ").unwrap_or(data))
        });
        let Some(first) = lines.next() else { return };
        let joined;
        let data = if let Some(second) = lines.next() {
            joined = [first, second]
                .into_iter()
                .chain(lines)
                .collect::<Vec<_>>()
                .join(&b'\n');
            &joined[..]
        } else {
            first
        };
        if data == b"[DONE]" {
            if self.meter.chat_finished {
                self.meter.complete();
            } else {
                self.meter.record = None;
            }
        } else if let Ok(value) = serde_json::from_slice(data) {
            self.meter.observe(&value);
        } else {
            self.meter.record = None;
        }
    }
}
