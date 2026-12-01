use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
use tauri::ipc::Channel;

const REPOSITORY: &str = "charliecola/proxy";
#[cfg(target_os = "macos")]
const ASSET_NAME: &str = "Proxy-macOS-universal.dmg";
#[cfg(not(target_os = "macos"))]
const ASSET_NAME: &str = "Proxy.exe";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    Preparing,
    Downloading,
    Verifying,
    Installing,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub phase: UpdatePhase,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

pub struct DownloadedUpdate {
    pub path: PathBuf,
    pub size: u64,
}

pub async fn check() -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .user_agent(concat!("ProxyDesktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .get(format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/latest"
        ))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| "无法连接 GitHub，请检查网络。")?;
    if response.status().as_u16() == 404 {
        return Ok(json!({"available":false,"message":"GitHub 暂无已发布的正式版本。"}));
    }
    if !response.status().is_success() {
        return Err(format!("GitHub 返回 HTTP {}", response.status()));
    }
    let release: Value = response.json().await.map_err(|_| "GitHub 返回格式无效。")?;
    let tag = release["tag_name"].as_str().ok_or("正式版本缺少版本号。")?;
    let remote =
        semver::Version::parse(tag.trim_start_matches('v')).map_err(|_| "远端版本号无效。")?;
    let local = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    let checksum_name = format!("{ASSET_NAME}.sha256");
    let includes = |name: &str| {
        release["assets"].as_array().is_some_and(|assets| {
            assets
                .iter()
                .any(|asset| asset["name"].as_str() == Some(name))
        })
    };
    if remote > local && !(includes(ASSET_NAME) && includes(&checksum_name)) {
        return Ok(
            json!({"available":false,"message":format!("v{remote} 尚未发布适用于本机的安装包及校验文件。")}),
        );
    }
    let available = remote > local;
    Ok(
        json!({"available":available,"version":remote.to_string(),"message":if available {format!("发现新版本 {remote}")}else{"当前已是最新版本。".into()},"notes":release["body"]}),
    )
}

pub async fn download(on_progress: &Channel<UpdateProgress>) -> Result<DownloadedUpdate, String> {
    let progress = |phase, downloaded_bytes, total_bytes| {
        let _ = on_progress.send(UpdateProgress {
            phase,
            downloaded_bytes,
            total_bytes,
        });
    };
    progress(UpdatePhase::Preparing, 0, None);
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .user_agent(concat!("ProxyDesktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let release: Value = client
        .get(format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/latest"
        ))
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|_| "读取更新失败。")?
        .error_for_status()
        .map_err(|_| "没有可安装的正式版本。")?
        .json()
        .await
        .map_err(|_| "更新信息无效。")?;
    let remote = semver::Version::parse(
        release["tag_name"]
            .as_str()
            .ok_or("缺少版本号。")?
            .trim_start_matches('v'),
    )
    .map_err(|_| "版本号无效。")?;
    if remote <= semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap() {
        return Err("当前没有更高版本。".into());
    }
    let assets = release["assets"]
        .as_array()
        .ok_or("正式版本没有安装文件。")?;
    let asset = assets
        .iter()
        .find(|x| x["name"] == ASSET_NAME)
        .ok_or("正式版本未提供适用于本机的安装包。")?;
    let checksum_name = format!("{ASSET_NAME}.sha256");
    let checksum = assets
        .iter()
        .find(|x| x["name"].as_str() == Some(checksum_name.as_str()))
        .ok_or("正式版本未提供校验文件。")?;
    let asset_url = allowed_url(asset)?;
    let checksum_url = allowed_url(checksum)?;
    let expected = client
        .get(checksum_url)
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|_| "下载校验文件失败。")?
        .error_for_status()
        .map_err(|_| "校验文件不存在。")?
        .text()
        .await
        .map_err(|_| "校验文件无效。")?;
    let expected = expected.split_whitespace().next().ok_or("校验文件为空。")?;
    if expected.len() != 64 || !expected.bytes().all(|x| x.is_ascii_hexdigit()) {
        return Err("SHA-256 校验值无效。".into());
    }
    let asset_size = asset["size"].as_u64().filter(|size| *size > 0);
    progress(UpdatePhase::Downloading, 0, asset_size);
    let response = client
        .get(asset_url)
        .send()
        .await
        .map_err(|_| "下载更新失败。")?
        .error_for_status()
        .map_err(|_| "更新文件不可用。")?;
    let total_bytes = response
        .content_length()
        .filter(|size| *size > 0)
        .or(asset_size);
    if total_bytes.is_some_and(|size| size > 256 * 1024 * 1024) {
        return Err("更新文件超过 256 MiB。".into());
    }
    progress(UpdatePhase::Downloading, 0, total_bytes);
    use futures_util::StreamExt;
    let mut source = response.bytes_stream();
    let mut bytes = Vec::new();
    let mut last_progress = Instant::now();
    while let Some(chunk) = source.next().await {
        let chunk = chunk.map_err(|_| "更新下载中断。")?;
        if bytes.len() + chunk.len() > 256 * 1024 * 1024 {
            return Err("更新文件超过 256 MiB。".into());
        }
        bytes.extend_from_slice(&chunk);
        if last_progress.elapsed() >= Duration::from_millis(100) {
            progress(UpdatePhase::Downloading, bytes.len() as u64, total_bytes);
            last_progress = Instant::now();
        }
    }
    let size = bytes.len() as u64;
    progress(UpdatePhase::Downloading, size, total_bytes);
    if total_bytes.is_some_and(|total| size != total) {
        return Err("更新文件下载不完整，请重试。".into());
    }
    progress(UpdatePhase::Verifying, size, Some(size));
    #[cfg(target_os = "macos")]
    let format_ok = bytes.len() >= 512 && bytes[bytes.len() - 512..].starts_with(b"koly");
    #[cfg(not(target_os = "macos"))]
    let format_ok = bytes.starts_with(b"MZ");
    if !format_ok || hex::encode(Sha256::digest(&bytes)) != expected.to_ascii_lowercase() {
        return Err("更新文件校验失败，未安装。".into());
    }
    let directory = std::env::temp_dir().join(format!("Proxy-update-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&directory).map_err(|_| "创建更新目录失败。")?;
    let executable = directory.join(ASSET_NAME);
    fs::write(&executable, bytes).map_err(|_| "保存更新失败。")?;
    Ok(DownloadedUpdate {
        path: executable,
        size,
    })
}

fn allowed_url(asset: &Value) -> Result<String, String> {
    let address = asset["browser_download_url"]
        .as_str()
        .ok_or("缺少更新地址。")?;
    let url = url::Url::parse(address).map_err(|_| "更新地址无效。")?;
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || !url
            .path()
            .starts_with(&format!("/{REPOSITORY}/releases/download/"))
    {
        return Err("更新地址不属于此应用的 GitHub 仓库。".into());
    }
    Ok(address.into())
}

#[cfg(target_os = "macos")]
pub fn open_disk_image(download: PathBuf) -> Result<(), String> {
    let status = Command::new("/usr/bin/open")
        .arg(download)
        .status()
        .map_err(|error| format!("无法打开磁盘映像：{error}"))?;
    if !status.success() {
        return Err("系统未能打开安装包。".into());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn launch_replacement(download: PathBuf) -> Result<(), String> {
    let target = std::env::current_exe().map_err(|_| "无法定位当前程序。")?;
    let directory = download.parent().ok_or("更新目录无效。")?;
    let script = directory.join("install.ps1");
    let content = r#"param([int]$AppPid,[string]$Target,[string]$Download)
$ErrorActionPreference = 'Stop'
$backup = $Target + '.update-backup'
try {
    Wait-Process -Id $AppPid -Timeout 45 -ErrorAction SilentlyContinue
    if (Get-Process -Id $AppPid -ErrorAction SilentlyContinue) { exit 1 }
    Copy-Item -LiteralPath $Target -Destination $backup -Force
    Copy-Item -LiteralPath $Download -Destination $Target -Force
    $process = Start-Process -FilePath $Target -PassThru
    if ($process.WaitForExit(8000)) { throw 'Updated application exited before becoming ready.' }
    Remove-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue
} catch {
    if (Test-Path -LiteralPath $backup) { Copy-Item -LiteralPath $backup -Destination $Target -Force; Start-Process -FilePath $Target }
}
"#;
    fs::write(&script, content).map_err(|_| "无法准备更新助手。")?;
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script)
        .arg("-AppPid")
        .arg(std::process::id().to_string())
        .arg("-Target")
        .arg(target)
        .arg("-Download")
        .arg(download);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command.spawn().map_err(|_| "无法启动更新助手。")?;
    Ok(())
}
