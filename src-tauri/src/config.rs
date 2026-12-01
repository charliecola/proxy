use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use url::Url;

pub const DEFAULT_PORT: u16 = 18765;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub protocol: String,
    pub reasoning: String,
    pub force_model: bool,
    #[serde(default = "sync_prompt_default")]
    pub sync_model_prompt: bool,
    pub proxy_url: String,
    pub models: Vec<String>,
}

fn sync_prompt_default() -> bool {
    true
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "星驰".into(),
            base_url: "https://api.xingchiapi.com/v1".into(),
            api_key: String::new(),
            model: "gpt-6.1-sol".into(),
            protocol: "responses".into(),
            reasoning: "high".into(),
            force_model: true,
            sync_model_prompt: sync_prompt_default(),
            proxy_url: String::new(),
            models: vec![],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub schema_version: u32,
    pub selected_id: String,
    pub port: u16,
    pub lan: bool,
    pub theme: String,
    #[serde(default)]
    pub launch_on_login: bool,
    #[serde(default)]
    pub auto_start_proxy: bool,
    pub profiles: Vec<Profile>,
}

impl Default for Settings {
    fn default() -> Self {
        let profile = Profile::default();
        Self {
            schema_version: 1,
            selected_id: profile.id.clone(),
            port: DEFAULT_PORT,
            lan: true,
            theme: "light".into(),
            launch_on_login: false,
            auto_start_proxy: false,
            profiles: vec![profile],
        }
    }
}

impl Profile {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("请填写中转名称。".into());
        }
        let url =
            Url::parse(self.base_url.trim()).map_err(|_| "请填写完整的 HTTP(S) API 地址。")?;
        if !["https", "http"].contains(&url.scheme())
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("API 地址不能包含账号、密码、查询参数或片段。".into());
        }
        if self.model.trim().is_empty() || self.model.len() > 256 {
            return Err("请选择或输入目标模型。".into());
        }
        if !["responses", "chat"].contains(&self.protocol.as_str()) {
            return Err("上游接口类型无效。".into());
        }
        if ![
            "follow", "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
        ]
        .contains(&self.reasoning.as_str())
        {
            return Err("推理强度无效。".into());
        }
        if self.api_key.contains(['\r', '\n']) {
            return Err("密钥中不能包含换行符。".into());
        }
        if !self.proxy_url.is_empty() {
            let proxy =
                Url::parse(&self.proxy_url).map_err(|_| "请填写有效的 HTTP(S) 出站代理地址。")?;
            if !["http", "https"].contains(&proxy.scheme())
                || proxy.host_str().is_none()
                || !proxy.username().is_empty()
                || proxy.password().is_some()
                || proxy.query().is_some()
                || proxy.fragment().is_some()
                || proxy.path() != "/"
            {
                return Err("出站代理只支持不含账号密码的 HTTP(S) 地址。".into());
            }
        }
        Ok(())
    }

    pub fn endpoint(&self, suffix: &str) -> String {
        let root = self.base_url.trim().trim_end_matches('/');
        if let Ok(url) = Url::parse(root) {
            if url.path().is_empty() || url.path() == "/" {
                return format!("{root}/v1{suffix}");
            }
        }
        format!("{root}{suffix}")
    }
}

impl Settings {
    pub fn selected(&self) -> Result<Profile, String> {
        self.profiles
            .iter()
            .find(|p| p.id == self.selected_id)
            .cloned()
            .ok_or_else(|| "找不到当前中转配置。".into())
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err("配置文件版本不受支持。".into());
        }
        if self.port < 1024 {
            return Err("监听端口范围为 1024–65535。".into());
        }
        if self.profiles.is_empty() {
            return Err("请至少保留一个中转配置。".into());
        }
        if !["light", "dark"].contains(&self.theme.as_str()) {
            return Err("主题设置无效。".into());
        }
        let mut ids = std::collections::HashSet::new();
        for profile in &self.profiles {
            profile.validate()?;
            if profile.id.is_empty() || !ids.insert(&profile.id) {
                return Err("中转配置标识重复或为空。".into());
            }
        }
        self.selected()?;
        Ok(())
    }
}

pub fn path() -> Result<PathBuf, String> {
    dirs::config_dir()
        .map(|root| root.join("com.charliecola.proxy").join("settings.json"))
        .ok_or_else(|| "无法取得当前用户的配置目录。".into())
}

pub fn read(path: &Path) -> Result<Settings, String> {
    if !path.exists() {
        let settings = if cfg!(windows) {
            legacy_settings()?.unwrap_or_default()
        } else {
            Settings::default()
        };
        write(path, &settings)?;
        return Ok(settings);
    }
    let bytes = fs::read(path).map_err(|e| format!("读取配置失败：{e}"))?;
    let settings: Settings =
        serde_json::from_slice(&bytes).map_err(|e| format!("配置 JSON 无效，原文件已保留：{e}"))?;
    settings.validate()?;
    Ok(settings)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LegacySettings {
    profiles: Vec<LegacyProfile>,
    selected_id: String,
    port: u16,
    lan: bool,
    dark_mode: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LegacyProfile {
    id: String,
    name: String,
    base_url: String,
    key: String,
    model: String,
    protocol: String,
    reasoning: String,
    force_model: bool,
    proxy_url: String,
    models: Vec<String>,
}

fn legacy_settings() -> Result<Option<Settings>, String> {
    let executable = std::env::current_exe().map_err(|_| "无法定位程序目录。")?;
    let Some(parent) = executable.parent() else {
        return Ok(None);
    };
    let old = parent.join("代理.exe");
    if old == executable || !old.exists() {
        return Ok(None);
    }
    let mut file = fs::File::open(&old).map_err(|_| "无法读取同目录的旧版配置。")?;
    const MARKER: &[u8] = b"PROXY-CONFIG-V1!";
    let length = file.metadata().map_err(|e| e.to_string())?.len();
    let footer = (MARKER.len() + 8) as u64;
    if length < footer {
        return Ok(None);
    }
    file.seek(SeekFrom::End(-(footer as i64)))
        .map_err(|e| e.to_string())?;
    let mut size = [0u8; 8];
    let mut marker = vec![0; MARKER.len()];
    file.read_exact(&mut size)
        .and_then(|_| file.read_exact(&mut marker))
        .map_err(|e| e.to_string())?;
    if marker != MARKER {
        return Ok(None);
    }
    let count = u64::from_le_bytes(size);
    if count > 4 * 1024 * 1024 || count > length - footer {
        return Err("旧版配置尾部长度无效，未修改旧文件。".into());
    }
    file.seek(SeekFrom::Start(length - footer - count))
        .map_err(|e| e.to_string())?;
    let mut bytes = vec![0; count as usize];
    file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    let old: LegacySettings =
        serde_json::from_slice(&bytes).map_err(|_| "旧版内嵌配置格式无效。")?;
    let profiles = old
        .profiles
        .into_iter()
        .map(|p| Profile {
            id: p.id,
            name: p.name,
            base_url: p.base_url,
            api_key: p.key,
            model: p.model,
            protocol: p.protocol,
            reasoning: p.reasoning,
            force_model: p.force_model,
            sync_model_prompt: sync_prompt_default(),
            proxy_url: p.proxy_url,
            models: p.models,
        })
        .collect();
    let settings = Settings {
        schema_version: 1,
        selected_id: old.selected_id,
        port: old.port,
        lan: old.lan,
        theme: if old.dark_mode {
            "dark".into()
        } else {
            "light".into()
        },
        launch_on_login: false,
        auto_start_proxy: false,
        profiles,
    };
    settings.validate()?;
    Ok(Some(settings))
}

pub fn write(path: &Path, settings: &Settings) -> Result<(), String> {
    settings.validate()?;
    let parent = path.parent().ok_or("配置目录无效。")?;
    fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;
    let temporary = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
    let mut file = fs::File::create(&temporary).map_err(|e| format!("写入配置失败：{e}"))?;
    file.write_all(&data)
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("保存配置失败：{e}"))?;
    if path.exists() {
        fs::copy(path, path.with_extension("json.bak"))
            .map_err(|e| format!("备份配置失败：{e}"))?;
    }
    fs::rename(&temporary, path).map_err(|e| format!("替换配置失败：{e}"))?;
    Ok(())
}
