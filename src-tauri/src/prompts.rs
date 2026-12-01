use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{btree_map::Entry, BTreeMap},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const PERSONALITY: &str = "{{ personality }}";
type Variants = BTreeMap<&'static str, String>;

type Models = BTreeMap<String, Option<Variants>>;

#[derive(Default)]
pub struct Catalog {
    client: Models,
    desktop: Option<(String, Models)>,
}

#[derive(Deserialize)]
struct CatalogConfig {
    model_catalog_json: Option<PathBuf>,
}

fn read_local(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?.take(16 * 1024 * 1024 + 1);
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    (file.limit() > 0).then_some(text)
}

fn variants(model: &Value) -> Variants {
    let mut out = Variants::new();
    let mut add = |kind, text: &str| {
        if !text.trim().is_empty() {
            // Keep the separator and any client instructions after the matched text verbatim.
            out.insert(kind, text.trim_end_matches(['\r', '\n']).to_owned());
        }
    };
    if let Some(base) = model["base_instructions"].as_str() {
        add("base", base);
    }
    let messages = &model["model_messages"];
    if let Some(template) = messages["instructions_template"].as_str() {
        if template.contains(PERSONALITY) {
            for kind in [
                "personality_default",
                "personality_friendly",
                "personality_pragmatic",
            ] {
                if let Some(style) = messages["instructions_variables"][kind].as_str() {
                    add(kind, &template.replace(PERSONALITY, style));
                }
            }
        } else if model["base_instructions"].as_str() != Some(template) {
            add("default", template);
        }
    }
    out
}

fn client_models(home: &Path) -> Option<Models> {
    let active = read_local(&home.join("config.toml"))
        .and_then(|text| toml::from_str::<CatalogConfig>(text.trim_start_matches('\u{feff}')).ok())
        .and_then(|config| config.model_catalog_json)
        .map(|path| home.join(path))
        .unwrap_or_else(|| home.join("models_cache.json"));
    parse_models(&read_local(&active)?)
}

fn parse_models(text: &str) -> Option<Models> {
    let file: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let models = file["models"].as_array()?;
    let mut result = Models::new();
    for model in models {
        let Some(slug) = model["slug"].as_str() else {
            continue;
        };
        let values = variants(model);
        if values.is_empty() {
            continue;
        }
        match result.entry(slug.to_owned()) {
            Entry::Vacant(entry) => {
                entry.insert(Some(values));
            }
            Entry::Occupied(mut entry) if entry.get().as_ref() != Some(&values) => {
                entry.insert(None);
            }
            _ => {}
        }
    }
    Some(result)
}

#[cfg(windows)]
fn desktop_models() -> Option<(String, Models)> {
    use std::{os::windows::process::CommandExt, process::Command};
    use windows::{core::HSTRING, Management::Deployment::PackageManager};
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    // PATH can point to a different, older standalone Codex CLI.
    let packages = PackageManager::new()
        .ok()?
        .FindPackagesByUserSecurityIdPackageFamilyName(
            &HSTRING::new(),
            &HSTRING::from("OpenAI.Codex_2p2nqsd0c76g0"),
        )
        .ok()?;
    let ((major, minor, build, revision), exe) = packages
        .First()
        .ok()?
        .filter_map(|package| {
            let version = package.Id().ok()?.Version().ok()?;
            let path = PathBuf::from(package.InstalledPath().ok()?.to_os_string())
                .join("app/resources/codex.exe");
            path.is_file().then_some((
                (
                    version.Major,
                    version.Minor,
                    version.Build,
                    version.Revision,
                ),
                path,
            ))
        })
        .max_by_key(|(v, _)| *v)?;
    let output = Command::new(exe)
        .args(["debug", "models", "--bundled"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let models = parse_models(std::str::from_utf8(&output.stdout).ok()?)?;
    Some((format!("{major}.{minor}.{build}.{revision}"), models))
}

#[cfg(target_os = "macos")]
fn desktop_models() -> Option<(String, Models)> {
    use std::process::Command;
    let user_apps = dirs::home_dir().map(|p| p.join("Applications"));
    std::iter::once(PathBuf::from("/Applications"))
        .chain(user_apps)
        .find_map(|root| {
            let contents = root.join("Codex.app/Contents");
            let exe = contents.join("Resources/codex");
            if !exe.is_file() {
                return None;
            }
            let output = Command::new(exe)
                .args(["debug", "models", "--bundled"])
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            let models = parse_models(std::str::from_utf8(&output.stdout).ok()?)?;
            let version = Command::new("/usr/bin/plutil")
                .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
                .arg(contents.join("Info.plist"))
                .output()
                .ok()
                .filter(|out| out.status.success())
                .and_then(|out| String::from_utf8(out.stdout).ok())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "macOS".into());
            Some((version, models))
        })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn desktop_models() -> Option<(String, Models)> {
    None
}

impl Catalog {
    pub fn local() -> Self {
        let home = std::env::var_os("CODEX_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|p| p.join(".codex")));
        Self {
            client: home.as_deref().and_then(client_models).unwrap_or_default(),
            desktop: desktop_models(),
        }
    }

    pub fn rewrite(&self, source: &str, target: &str, responses: bool, body: &mut Value) -> String {
        let Some((version, bundled)) = &self.desktop else {
            return "保留原文：无法读取 Codex 桌面版内置模板目录".into();
        };
        let after = match bundled.get(target) {
            Some(Some(v)) => v,
            Some(None) => {
                return format!("保留原文：Codex 桌面版 {version} 中目标模型的模板不唯一")
            }
            None => return format!("保留原文：Codex 桌面版 {version} 未收录目标模型模板"),
        };
        let before = [
            self.client.get(source).and_then(Option::as_ref),
            bundled.get(source).and_then(Option::as_ref),
        ];
        if before.iter().all(Option::is_none) {
            return "保留原文：未找到客户端模型模板".into();
        }
        let swap_field = |v: &mut Value| {
            swap(v, &before, after)
                .map(|status| format!("{status}（Codex 桌面版 {version} 内置目录）"))
        };
        if responses {
            if let Some(status) = body.get_mut("instructions").and_then(swap_field) {
                return status;
            }
        }
        let key = if responses { "input" } else { "messages" };
        let text_type = if responses { "input_text" } else { "text" };
        if let Some(messages) = body.get_mut(key).and_then(Value::as_array_mut) {
            // Only leading instruction messages belong to this request's instruction block.
            for message in messages {
                if !matches!(message["role"].as_str(), Some("system" | "developer"))
                    || (responses && !message["type"].is_null() && message["type"] != "message")
                {
                    break;
                }
                let Some(content) = message.get_mut("content") else {
                    continue;
                };
                if let Some(status) = swap_field(content) {
                    return status;
                }
                if let Some(parts) = content.as_array_mut() {
                    for part in parts {
                        if part["type"] == text_type {
                            if let Some(status) = part.get_mut("text").and_then(swap_field) {
                                return status;
                            }
                        }
                    }
                }
            }
        }
        "保留原文：请求未匹配到客户端内置模板".into()
    }
}

fn swap(value: &mut Value, before: &[Option<&Variants>], after: &Variants) -> Option<&'static str> {
    let input = value.as_str()?;
    let mut longest = 0;
    let mut result: Option<&str> = None;
    for (kind, old) in before.iter().flatten().flat_map(|v| v.iter()) {
        let Some(tail) = input.strip_prefix(old) else {
            continue;
        };
        if old.len() < longest
            || !(tail.is_empty() || tail.starts_with('\n') || tail.starts_with("\r\n"))
        {
            continue;
        }
        let new = after
            .get(kind)
            .or_else(|| after.get("base"))
            .or_else(|| after.get("default"))
            .or_else(|| after.get("personality_default"))
            .map(String::as_str);
        if old.len() > longest {
            longest = old.len();
            result = new;
        } else if result != new {
            result = None;
        }
    }
    if longest == 0 {
        return None;
    }
    let Some(new) = result else {
        return Some("保留原文：无法确定对应的模板变体");
    };
    if new == &input[..longest] {
        return Some("模板相同，已保留");
    }
    *value = Value::String(format!("{new}{}", &input[longest..]));
    Some("已替换为目标模型模板")
}
