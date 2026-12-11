use crate::prompts::{parse_models, Models};
use reqwest::{header, Client, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};

// Unmodified OpenAI Codex catalog. Its license and notice are in public/licenses.
const BUNDLED: &str = include_str!("../resources/codex-models.json");
const URL: &str =
    "https://raw.githubusercontent.com/openai/codex/main/codex-rs/models-manager/models.json";
const LIMIT: usize = 4 * 1024 * 1024;
const KEEP: usize = 3;

pub struct Snapshot {
    pub models: Models,
    pub id: String,
    raw: String,
}

impl Snapshot {
    fn parse(raw: String) -> Result<Self, String> {
        if raw.len() > LIMIT {
            return Err("官方目录超过大小限制".into());
        }
        let models = parse_models(&raw)
            .filter(|m| !m.is_empty() && m.values().all(Option::is_some))
            .ok_or("官方目录无有效模板或包含冲突的模型记录")?;
        let id = hex::encode(Sha256::digest(raw.as_bytes()));
        Ok(Self { models, id, raw })
    }
}

#[derive(Serialize, Deserialize)]
struct Cache<T> {
    bundled: String,
    etag: Option<String>,
    catalogs: Vec<T>,
}

#[derive(Default)]
pub struct Updates {
    pub versions: Vec<Arc<Snapshot>>,
    pub current: bool,
    etag: Option<String>,
}

pub struct OfficialCatalog {
    pub bundled: Snapshot,
    pub updates: RwLock<Updates>,
    path: Option<PathBuf>,
}

impl OfficialCatalog {
    pub fn load() -> Self {
        let path = dirs::cache_dir().map(|root| {
            root.join("com.charliecola.proxy")
                .join("codex-prompts-v1.json")
        });
        let bundled = Snapshot::parse(BUNDLED.to_owned()).expect("invalid bundled Codex catalog");
        let updates = path
            .as_deref()
            .and_then(|p| read_cache(p, &bundled.id))
            .unwrap_or_default();
        Self {
            bundled,
            updates: RwLock::new(updates),
            path,
        }
    }

    pub async fn refresh(&self) -> Result<String, String> {
        let client = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(45))
            .user_agent(concat!("ProxyDesktop/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| e.to_string())?;
        let etag = self.updates.read().unwrap().etag.clone();
        let mut request = client.get(URL);
        if let Some(tag) = &etag {
            request = request.header(header::IF_NONE_MATCH, tag);
        }
        let mut response = request
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?;
        if response.status() == StatusCode::NOT_MODIFIED && etag.is_some() {
            return Ok("Codex 提示词已是最新。".into());
        }
        if response.status() != StatusCode::OK {
            return Err(format!("GitHub 返回 HTTP {}", response.status()));
        }
        if response.content_length().is_some_and(|v| v > LIMIT as u64) {
            return Err("官方目录超过大小限制".into());
        }
        let etag = response
            .headers()
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .filter(|v| v.len() <= 256)
            .map(str::to_owned);
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| e.without_url().to_string())?
        {
            if chunk.len() > LIMIT - bytes.len() {
                return Err("官方目录超过大小限制".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        let latest = Arc::new(Snapshot::parse(
            String::from_utf8(bytes).map_err(|_| "目录不是 UTF-8")?,
        )?);
        let mut versions = vec![latest.clone()];
        versions.extend(
            self.updates
                .read()
                .unwrap()
                .versions
                .iter()
                .filter(|v| v.id != latest.id)
                .take(KEEP - 1)
                .cloned(),
        );
        let path = self.path.as_deref().ok_or("未找到本机缓存目录")?;
        write_cache(
            path,
            &Cache {
                bundled: self.bundled.id.clone(),
                etag: etag.clone(),
                catalogs: versions.iter().map(|v| v.raw.as_str()).collect(),
            },
        )
        .map_err(|e| format!("保存目录失败：{e}"))?;
        *self.updates.write().unwrap() = Updates {
            versions,
            etag,
            current: true,
        };
        Ok(format!(
            "已核对 Codex 官方提示词：{} 个模型（{}）。",
            latest.models.len(),
            &latest.id[..8]
        ))
    }
}

fn read_cache(path: &Path, bundled_id: &str) -> Option<Updates> {
    let mut file = fs::File::open(path)
        .ok()?
        .take((LIMIT * KEEP * 2 + 4096) as u64 + 1);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    if file.limit() == 0 {
        return None;
    }
    let cache: Cache<String> = serde_json::from_slice(&bytes).ok()?;
    if cache.catalogs.is_empty() || cache.catalogs.len() > KEEP {
        return None;
    }
    let versions: Vec<_> = cache
        .catalogs
        .into_iter()
        .map(|s| Snapshot::parse(s).map(Arc::new))
        .collect::<Result<_, _>>()
        .ok()?;
    // An older executable's cache can recognize old clients, but must not outrank a new bundle.
    let current = cache.bundled == bundled_id;
    let etag = cache.etag.filter(|v| {
        current && !v.is_empty() && v.len() <= 256 && header::HeaderValue::from_str(v).is_ok()
    });
    Some(Updates {
        versions,
        current,
        etag,
    })
}

fn write_cache(path: &Path, cache: &Cache<&str>) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let bytes = serde_json::to_vec(cache)?;
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = file.write_all(&bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
