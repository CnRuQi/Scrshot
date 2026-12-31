use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::config::{AppConfig, APP_VERSION};
use super::downloader::{
    download_file, DownloadError, DownloadOptions, DownloadPhase, DownloadProgress,
};
use super::formula::{read_http_string_capped, sanitize_filename_token};
use super::paths::{exe_dir, temp_dir};
use super::proxy::build_ureq_agent;

const MAX_UPDATE_ZIP_BYTES: u64 = 512 * 1024 * 1024;
const MAX_UPDATE_ZIP_ENTRIES: usize = 4096;
const MAX_UPDATE_EXTRACTED_BYTES: u64 = 256 * 1024 * 1024;

const GITHUB_VERSION_JSON: &str =
    "https://github.com/CnRuQi/Scrshot/releases/latest/download/version.json";
const GITHUB_RELEASES_LATEST_WEB: &str = "https://github.com/CnRuQi/Scrshot/releases/latest";
const GITHUB_API_LATEST: &str = "https://api.github.com/repos/CnRuQi/Scrshot/releases/latest";
const GITHUB_API_TAG_PREFIX: &str = "https://api.github.com/repos/CnRuQi/Scrshot/releases/tags/";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub version: String,
    pub tag_name: String,
    pub title: String,
    pub release_notes: String,
    pub published_at: String,
    pub asset_name: String,
    pub size_bytes: u64,
    pub download_url: String,
    pub has_update: bool,
    /// 期望的更新包 SHA-256（来自 version.json 或 GitHub Release asset digest）。
    #[serde(default)]
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub enum CheckOutcome {
    UpdateAvailable(Box<UpdateInfo>),
    UpToDate,
}

pub fn compare_semver(current: &str, remote: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.trim()
            .trim_start_matches(['v', 'V'])
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let a = parse(current);
    let b = parse(remote);
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let av = a.get(i).copied().unwrap_or(0);
        let bv = b.get(i).copied().unwrap_or(0);
        if av != bv {
            return av.cmp(&bv);
        }
    }
    std::cmp::Ordering::Equal
}

pub fn parse_version_json(json_text: &str, current_version: &str) -> Result<CheckOutcome, String> {
    let clean = json_text.trim_start_matches('\u{feff}');
    let obj: Value = serde_json::from_str(clean)
        .map_err(|_| "解析 version.json 失败 (JSON 格式错误)".to_string())?;
    let raw_ver = obj
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if raw_ver.is_empty() {
        return Err("version.json 缺少 version 字段".into());
    }
    let remote_ver = raw_ver.trim_start_matches(['v', 'V']).to_string();
    let tag_name = obj
        .get("tagName")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("v{remote_ver}"));
    let has_newer = compare_semver(current_version, &remote_ver) == std::cmp::Ordering::Less;
    if !has_newer {
        return Ok(CheckOutcome::UpToDate);
    }

    let asset_name = obj
        .get("zipName")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("scrshot-{tag_name}-windows-x64.zip"));
    let download_url = obj
        .get("zipUrl")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            format!("https://github.com/CnRuQi/Scrshot/releases/download/{tag_name}/{asset_name}")
        });
    let size_bytes = obj.get("sizeBytes").and_then(|v| v.as_u64()).unwrap_or(0);
    let release_notes = obj
        .get("notes")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let sha256 = match obj
        .get("sha256")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => normalize_sha256(raw)
            .ok_or_else(|| "version.json 的 sha256 字段格式无效".to_string())?,
        None => String::new(),
    };

    Ok(CheckOutcome::UpdateAvailable(Box::new(UpdateInfo {
        version: remote_ver,
        tag_name: tag_name.clone(),
        title: format!("Scrshot {tag_name}"),
        release_notes,
        published_at: String::new(),
        asset_name,
        size_bytes,
        download_url,
        has_update: true,
        sha256,
    })))
}

pub fn extract_tag_from_release_url(url: &str) -> Option<String> {
    let marker = "/releases/tag/";
    let idx = url.find(marker)?;
    let rest = &url[idx + marker.len()..];
    let tag = rest.split(['?', '#', '/']).next()?.trim();
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

fn enrich_release_notes_best_effort(cfg: &AppConfig, info: &mut UpdateInfo) {
    let url = format!("{GITHUB_API_TAG_PREFIX}{}", info.tag_name);
    let agent = build_ureq_agent(cfg, 4);
    let Ok(resp) = agent
        .get(&url)
        .set(
            "User-Agent",
            &format!("Scrshot-App/{APP_VERSION} (Windows x64)"),
        )
        .set("Accept", "application/vnd.github.v3+json")
        .call()
    else {
        return;
    };
    let Ok(text) = read_http_string_capped(resp, 1024 * 1024) else {
        return;
    };
    let Ok(obj) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    if let Some(body) = obj
        .get("body")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        info.release_notes = body.to_string();
    }
    if let Some(name) = obj
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        info.title = name.trim().to_string();
    }
    if let Some(pub_at) = obj.get("published_at").and_then(|v| v.as_str()) {
        info.published_at = pub_at.to_string();
    }
}

fn check_via_github_api(cfg: &AppConfig) -> Result<CheckOutcome, String> {
    let agent = build_ureq_agent(cfg, 12);
    let resp = agent
        .get(GITHUB_API_LATEST)
        .set(
            "User-Agent",
            &format!("Scrshot-App/{APP_VERSION} (Windows x64)"),
        )
        .set("Accept", "application/vnd.github.v3+json")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => "未发现远端发布版本 (HTTP 404)".to_string(),
            ureq::Error::Status(403, _) => {
                "请求频率过高受限 (HTTP 403: API rate limit exceeded)".to_string()
            }
            other => format!("{other}"),
        })?;

    let text = read_http_string_capped(resp, 1024 * 1024)
        .map_err(|e| format!("读取远端版本信息失败: {e}"))?;
    let obj: Value = serde_json::from_str(&text)
        .map_err(|_| "解析远端版本信息失败 (JSON 格式错误)".to_string())?;
    let tag_name = obj
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tag_name.is_empty() {
        return Err("远端版本信息不完整 (缺少 tag_name)".into());
    }
    let remote_ver = tag_name.trim_start_matches(['v', 'V']).to_string();
    let has_newer = compare_semver(APP_VERSION, &remote_ver) == std::cmp::Ordering::Less;

    let mut info = UpdateInfo {
        version: remote_ver.clone(),
        tag_name: tag_name.clone(),
        title: obj
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| format!("Scrshot {tag_name}")),
        release_notes: obj
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        published_at: obj
            .get("published_at")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        has_update: has_newer,
        ..Default::default()
    };

    if let Some(assets) = obj.get("assets").and_then(|v| v.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let low = name.to_ascii_lowercase();
            if low.contains("scrshot-") && low.ends_with("-windows-x64.zip") {
                info.asset_name = name.to_string();
                info.size_bytes = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                info.download_url = a
                    .get("browser_download_url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                info.sha256 = a
                    .get("digest")
                    .and_then(|v| v.as_str())
                    .and_then(normalize_sha256)
                    .unwrap_or_default();
                break;
            }
        }
        if info.download_url.is_empty() {
            for a in assets {
                let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let low = name.to_ascii_lowercase();
                if low.ends_with(".zip") && !low.contains("plugin") {
                    info.asset_name = name.to_string();
                    info.size_bytes = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                    info.download_url = a
                        .get("browser_download_url")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    info.sha256 = a
                        .get("digest")
                        .and_then(|v| v.as_str())
                        .and_then(normalize_sha256)
                        .unwrap_or_default();
                    break;
                }
            }
        }
    }

    if !has_newer {
        Ok(CheckOutcome::UpToDate)
    } else if info.download_url.is_empty() {
        Err(format!(
            "发现新版本 v{remote_ver} 但未找到可用的 Windows 更新包"
        ))
    } else {
        Ok(CheckOutcome::UpdateAvailable(Box::new(info)))
    }
}

pub fn build_tag_version_json_url(tag: &str) -> String {
    format!("https://github.com/CnRuQi/Scrshot/releases/download/{tag}/version.json")
}

pub fn check_for_updates(cfg: &AppConfig) -> Result<CheckOutcome, String> {
    let ua = format!("Scrshot-App/{APP_VERSION} (Windows x64)");
    let agent = build_ureq_agent(cfg, 12);

    // Tier 1: GitHub web /releases/latest redirect (uncached, no API rate limit) + tag-pinned version.json
    let tier1_err = match agent
        .get(GITHUB_RELEASES_LATEST_WEB)
        .set("User-Agent", &ua)
        .set("Cache-Control", "no-cache")
        .set("Pragma", "no-cache")
        .call()
    {
        Ok(resp) => {
            let final_url = resp.get_url().to_string();
            match extract_tag_from_release_url(&final_url) {
                Some(tag) => {
                    let remote_ver = tag.trim_start_matches(['v', 'V']).to_string();
                    if compare_semver(APP_VERSION, &remote_ver) != std::cmp::Ordering::Less {
                        return Ok(CheckOutcome::UpToDate);
                    }
                    let pinned_url = build_tag_version_json_url(&tag);
                    let mut info = agent
                        .get(&pinned_url)
                        .set("User-Agent", &ua)
                        .set("Cache-Control", "no-cache")
                        .call()
                        .ok()
                        .and_then(|r| read_http_string_capped(r, 256 * 1024).ok())
                        .and_then(|txt| match parse_version_json(&txt, APP_VERSION) {
                            Ok(CheckOutcome::UpdateAvailable(i)) => Some(*i),
                            _ => None,
                        })
                        .unwrap_or_else(|| {
                            let asset_name = format!("scrshot-{tag}-windows-x64.zip");
                            let download_url = format!(
                                "https://github.com/CnRuQi/Scrshot/releases/download/{tag}/{asset_name}"
                            );
                            UpdateInfo {
                                version: remote_ver,
                                tag_name: tag.clone(),
                                title: format!("Scrshot {tag}"),
                                release_notes: String::new(),
                                published_at: String::new(),
                                asset_name,
                                size_bytes: 0,
                                download_url,
                                has_update: true,
                                sha256: String::new(),
                            }
                        });
                    if info.release_notes.trim().is_empty() {
                        enrich_release_notes_best_effort(cfg, &mut info);
                        if info.release_notes.trim().is_empty() {
                            info.release_notes = format!(
                                "发现新版本 Scrshot {tag}，点击「打开 GitHub 发布页」可查看完整更新日志。"
                            );
                        }
                    }
                    return Ok(CheckOutcome::UpdateAvailable(Box::new(info)));
                }
                None => format!("未能从重定向 URL 解析版本标签: {final_url}"),
            }
        }
        Err(e) => format!("网页重定向检测失败: {e}"),
    };
    crate::log_warn!("[Updater] Tier 1 失败，回退至防缓存 version.json: {tier1_err}");

    // Tier 2: Cache-busted GitHub Releases CDN version.json (no API rate limit)
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let bust_url = format!("{GITHUB_VERSION_JSON}?ts={ts}");
    let tier2_err = match agent
        .get(&bust_url)
        .set("User-Agent", &ua)
        .set("Cache-Control", "no-cache")
        .set("Pragma", "no-cache")
        .call()
    {
        Ok(resp) => match read_http_string_capped(resp, 256 * 1024) {
            Ok(text) => match parse_version_json(&text, APP_VERSION) {
                Ok(CheckOutcome::UpToDate) => return Ok(CheckOutcome::UpToDate),
                Ok(CheckOutcome::UpdateAvailable(mut info)) => {
                    if info.release_notes.trim().is_empty() {
                        enrich_release_notes_best_effort(cfg, &mut info);
                    }
                    return Ok(CheckOutcome::UpdateAvailable(info));
                }
                Err(e) => e,
            },
            Err(e) => format!("读取 version.json 失败: {e}"),
        },
        Err(e) => format!("CDN version.json 不可达: {e}"),
    };
    crate::log_warn!("[Updater] Tier 2 失败，回退至 GitHub API: {tier2_err}");

    // Tier 3: GitHub REST API fallback
    check_via_github_api(cfg).map_err(|tier3_err| {
        format!("检查更新失败（已尝试 3 条通道）：\n1) {tier1_err}\n2) {tier2_err}\n3) {tier3_err}")
    })
}

fn validate_update_zip(zip_path: &Path) -> bool {
    let Ok(file) = File::open(zip_path) else {
        return false;
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return false;
    };
    if archive.len() > MAX_UPDATE_ZIP_ENTRIES {
        return false;
    }
    let mut found_exe = false;
    let mut declared_total = 0u64;
    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else {
            return false;
        };
        if entry.enclosed_name().is_none() {
            return false;
        }
        declared_total = declared_total.saturating_add(entry.size());
        if declared_total > MAX_UPDATE_EXTRACTED_BYTES {
            return false;
        }
        if !entry.is_dir() && entry.size() > 0 && entry.name().eq_ignore_ascii_case("scrshot.exe") {
            found_exe = true;
        }
    }
    found_exe
}

pub(crate) fn normalize_sha256(raw: &str) -> Option<String> {
    let s = raw.trim();
    let s = s
        .strip_prefix("sha256:")
        .or_else(|| s.strip_prefix("SHA256:"))
        .unwrap_or(s)
        .trim()
        .to_ascii_lowercase();
    (s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s)
}

pub(crate) fn sha256_file_hex(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

pub fn download_update_zip<F>(
    info: &UpdateInfo,
    cfg: &AppConfig,
    cancel: Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(DownloadProgress),
{
    let url = info.download_url.trim();
    if !url.starts_with("https://") {
        return Err("未找到有效的 HTTPS 更新包下载地址".into());
    }
    let Some(expected_sha256) = normalize_sha256(&info.sha256) else {
        return Err("更新元数据缺少有效的 SHA-256 校验值，已中止下载".into());
    };
    let safe_ver = sanitize_filename_token(&info.version, "latest");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let zip_path = temp_dir().join(format!(
        "scrshot_update_{safe_ver}_{}_{stamp}.zip",
        std::process::id()
    ));
    let _ = fs::remove_file(&zip_path);

    let opts = DownloadOptions {
        url: url.to_string(),
        dest_path: zip_path.clone(),
        expected_size: info.size_bytes,
        max_bytes: MAX_UPDATE_ZIP_BYTES,
        threads: cfg.download_threads,
        auto_reconnect: cfg.download_auto_reconnect,
        user_agent: format!("Scrshot-App/{APP_VERSION} (Windows x64)"),
        ..DownloadOptions::default()
    };

    let received = download_file(&opts, cfg, cancel, &mut on_progress).map_err(|err| {
        let _ = fs::remove_file(&zip_path);
        match err {
            DownloadError::Cancelled => "已取消下载".into(),
            other => format!("下载更新失败: {other}"),
        }
    })?;

    if !validate_update_zip(&zip_path) {
        let _ = fs::remove_file(&zip_path);
        return Err("下载的更新包不完整或已损坏，请重试".into());
    }
    match sha256_file_hex(&zip_path) {
        Some(actual) if actual == expected_sha256 => {}
        _ => {
            let _ = fs::remove_file(&zip_path);
            return Err("更新包 SHA-256 校验失败，更新已中止".into());
        }
    }

    on_progress(DownloadProgress {
        phase: DownloadPhase::Downloading,
        downloaded_bytes: received,
        total_bytes: info.size_bytes.max(received),
        speed_mbs: 0.0,
        active_threads: 0,
        message: "下载完成".into(),
    });
    Ok(zip_path)
}

pub fn check_install_dir_writable() -> bool {
    crate::core::paths::dir_writable(&exe_dir())
}

pub(crate) fn select_update_target_dir(
    app_dir: &Path,
    dir_writable: bool,
    local_app_data: Option<PathBuf>,
) -> (PathBuf, bool) {
    if dir_writable {
        return (app_dir.to_path_buf(), false);
    }
    if let Some(base) = local_app_data {
        let target = base.join("Programs").join("Scrshot");
        if !paths_equal_ignore_case(&target, app_dir) {
            return (target, true);
        }
    }
    // Fallback: per-user Roaming app directory if LOCALAPPDATA is unavailable.
    if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
        let target = appdata.join("Scrshot").join("app");
        if !paths_equal_ignore_case(&target, app_dir) {
            return (target, true);
        }
    }
    (app_dir.to_path_buf(), false)
}

fn paths_equal_ignore_case(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches(['\\', '/']))
}

pub(crate) fn format_updater_cmd_raw_arg(
    bat_path: &Path,
    parent_pid: u32,
    zip_path: &Path,
    target_dir: &Path,
    extract_dir: &Path,
    old_dir: &Path,
) -> String {
    format!(
        "/c \"\"{}\" {} \"{}\" \"{}\" \"{}\" \"{}\"\"",
        bat_path.display(),
        parent_pid,
        zip_path.display(),
        target_dir.display(),
        extract_dir.display(),
        old_dir.display()
    )
}

pub(crate) fn generate_updater_batch_script() -> &'static str {
    concat!(
        "@echo off\r\n",
        "chcp 65001 >nul\r\n",
        "title Scrshot Auto Updater\r\n\r\n",
        "set OLD_PID=%~1\r\n",
        "set ZIP_FILE=%~2\r\n",
        "set TARGET_DIR=%~3\r\n",
        "set EXTRACT_DIR=%~4\r\n",
        "set OLD_DIR=%~5\r\n",
        "set LOG_FILE=%TEMP%\\scrshot_updater_last.log\r\n",
        "echo [Scrshot Updater] %DATE% %TIME% PID=%OLD_PID% TARGET=%TARGET_DIR% OLD=%OLD_DIR% > \"%LOG_FILE%\"\r\n\r\n",
        "if \"%OLD_PID%\"==\"\" goto close_dir_procs\r\n",
        "if \"%OLD_PID%\"==\"0\" goto close_dir_procs\r\n",
        "set WAIT_COUNT=0\r\n",
        ":wait_pid\r\n",
        "if %WAIT_COUNT% geq 5 goto close_dir_procs\r\n",
        "set /a WAIT_COUNT+=1\r\n",
        "tasklist /fi \"PID eq %OLD_PID%\" 2>nul | findstr /i \"%OLD_PID%\" >nul\r\n",
        "if %ERRORLEVEL% equ 0 (\r\n",
        "    timeout /t 1 /nobreak >nul\r\n",
        "    goto wait_pid\r\n",
        ")\r\n",
        ":close_dir_procs\r\n",
        "set \"SCRSHOT_TARGET_EXE=%TARGET_DIR%\\scrshot.exe\"\r\n",
        "set \"SCRSHOT_OLD_EXE=%OLD_DIR%\\scrshot.exe\"\r\n",
        "echo [Scrshot Updater] Closing residual processes for old/target exe >> \"%LOG_FILE%\"\r\n",
        "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command \"$paths = @($env:SCRSHOT_TARGET_EXE, $env:SCRSHOT_OLD_EXE) | ForEach-Object { [System.IO.Path]::GetFullPath($_) }; Get-Process -Name scrshot -ErrorAction SilentlyContinue | Where-Object { $_.Path -and ($paths -icontains [System.IO.Path]::GetFullPath($_.Path)) } | Stop-Process -Force -ErrorAction SilentlyContinue\" >> \"%LOG_FILE%\" 2>&1\r\n",
        "timeout /t 1 /nobreak >nul\r\n\r\n",
        "if exist \"%EXTRACT_DIR%\" rmdir /s /q \"%EXTRACT_DIR%\"\r\n",
        "mkdir \"%EXTRACT_DIR%\"\r\n",
        "tar.exe -xf \"%ZIP_FILE%\" -C \"%EXTRACT_DIR%\" >> \"%LOG_FILE%\" 2>&1\r\n",
        "if %ERRORLEVEL% neq 0 (\r\n",
        "    echo [Scrshot Updater] tar failed, falling back to Expand-Archive >> \"%LOG_FILE%\"\r\n",
        "    powershell.exe -NoProfile -NonInteractive -Command \"Expand-Archive -LiteralPath '%ZIP_FILE%' -DestinationPath '%EXTRACT_DIR%' -Force\" >> \"%LOG_FILE%\" 2>&1\r\n",
        ")\r\n\r\n",
        "if not exist \"%EXTRACT_DIR%\\scrshot.exe\" (\r\n",
        "    echo [!] 未在更新包中找到 scrshot.exe >> \"%LOG_FILE%\"\r\n",
        "    exit /b 1\r\n",
        ")\r\n\r\n",
        "robocopy \"%EXTRACT_DIR%\" \"%TARGET_DIR%\" /E /XD \"plugins\" \"config\" \"logs\" /XF \"*.ini\" \"*.log\" /R:5 /W:1 >> \"%LOG_FILE%\" 2>&1\r\n",
        "set RC=%ERRORLEVEL%\r\n",
        "echo [Scrshot Updater] robocopy RC=%RC% >> \"%LOG_FILE%\"\r\n",
        "if %RC% GEQ 8 (\r\n",
        "    echo [Scrshot Updater] Retry copy /Y >> \"%LOG_FILE%\"\r\n",
        "    copy /Y \"%EXTRACT_DIR%\\scrshot.exe\" \"%TARGET_DIR%\\scrshot.exe\" >> \"%LOG_FILE%\" 2>&1\r\n",
        ")\r\n",
        "if not exist \"%TARGET_DIR%\\scrshot.exe\" exit /b 1\r\n",
        "if /i not \"%OLD_DIR%\"==\"%TARGET_DIR%\" (\r\n",
        "    set \"ROAM_ROOT=%APPDATA%\\Scrshot\\Scrshot\"\r\n",
        "    if not exist \"%TARGET_DIR%\\config\" (\r\n",
        "        if exist \"%OLD_DIR%\\config\" (xcopy \"%OLD_DIR%\\config\" \"%TARGET_DIR%\\config\\\" /E /I /Y >nul 2>&1) else if exist \"%ROAM_ROOT%\\config\" (xcopy \"%ROAM_ROOT%\\config\" \"%TARGET_DIR%\\config\\\" /E /I /Y >nul 2>&1)\r\n",
        "    )\r\n",
        "    if not exist \"%TARGET_DIR%\\plugins\" (\r\n",
        "        if exist \"%OLD_DIR%\\plugins\" (xcopy \"%OLD_DIR%\\plugins\" \"%TARGET_DIR%\\plugins\\\" /E /I /Y >nul 2>&1) else if exist \"%ROAM_ROOT%\\plugins\" (xcopy \"%ROAM_ROOT%\\plugins\" \"%TARGET_DIR%\\plugins\\\" /E /I /Y >nul 2>&1)\r\n",
        "    )\r\n",
        "    echo [Scrshot Updater] Migrated per-user location, updating HKCU Run and shortcuts >> \"%LOG_FILE%\"\r\n",
        "    powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command \"try { $p = 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run'; $item = Get-ItemProperty $p -Name 'Scrshot' -ErrorAction SilentlyContinue; if ($item -and $item.Scrshot -like ('*' + $env:SCRSHOT_OLD_EXE + '*')) { Set-ItemProperty -Path $p -Name 'Scrshot' -Value ($item.Scrshot.Replace($env:SCRSHOT_OLD_EXE, $env:SCRSHOT_TARGET_EXE)) } } catch {}; try { $ws = New-Object -ComObject WScript.Shell; $dirs = @(\"$env:USERPROFILE\\Desktop\", \"$env:PUBLIC\\Desktop\", \"$env:APPDATA\\Microsoft\\Windows\\Start Menu\\Programs\"); foreach ($d in $dirs) { if (Test-Path $d) { Get-ChildItem -Path $d -Filter '*.lnk' -Recurse -ErrorAction SilentlyContinue | ForEach-Object { try { $s = $ws.CreateShortcut($_.FullName); if ($s.TargetPath -and ($s.TargetPath -ieq $env:SCRSHOT_OLD_EXE)) { $s.TargetPath = $env:SCRSHOT_TARGET_EXE; $s.WorkingDirectory = [System.IO.Path]::GetDirectoryName($env:SCRSHOT_TARGET_EXE); $s.Save() } } catch {} } } } } catch {}\" >> \"%LOG_FILE%\" 2>&1\r\n",
        ")\r\n",
        "echo [Scrshot Updater] Relaunching %TARGET_DIR%\\scrshot.exe >> \"%LOG_FILE%\"\r\n",
        "start \"\" explorer.exe \"%TARGET_DIR%\\scrshot.exe\"\r\n",
        "rmdir /s /q \"%EXTRACT_DIR%\" 2>nul\r\n",
        "del \"%ZIP_FILE%\" 2>nul\r\n",
        "(goto) 2>nul & del \"%~f0\"\r\n",
    )
}

/// 非管理员升级入口：全程 asInvoker 运行，绝不弹出 UAC。
/// 若当前安装目录普通用户不可写（如 Program Files），自动迁移到当前用户可写目录
/// (%LOCALAPPDATA%\Programs\Scrshot) 并在更新后更新自启项、用户快捷方式与配置。
pub fn execute_updater_and_restart(zip_path: &Path, parent_pid: u32) -> Result<(), String> {
    let app_dir = exe_dir();
    let writable = crate::core::paths::dir_writable(&app_dir);
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let (target_dir, migrated) = select_update_target_dir(&app_dir, writable, local_app_data);
    if target_dir != app_dir {
        fs::create_dir_all(&target_dir).map_err(|e| format!("无法创建当前用户安装目录: {e}"))?;
    }
    if !crate::core::paths::dir_writable(&target_dir) {
        return Err(format!(
            "更新目标目录不可写: {}\n请点击上方「GitHub」链接下载安装版手动安装。",
            target_dir.display()
        ));
    }
    if migrated {
        crate::log_info!(
            "[Updater] 安装目录不可写，将免管理员迁移升级至当前用户目录: {}",
            target_dir.display()
        );
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let extract_dir = temp_dir().join(format!("scrshot_update_unpack_{stamp}"));
    let bat_path = temp_dir().join(format!("scrshot_updater_{stamp}.bat"));

    let bat_content = generate_updater_batch_script();
    fs::write(&bat_path, bat_content.as_bytes())
        .map_err(|e| format!("无法创建升级辅助脚本: {e}"))?;

    let params = format_updater_cmd_raw_arg(
        &bat_path,
        parent_pid,
        zip_path,
        &target_dir,
        &extract_dir,
        &app_dir,
    );
    let mut cmd = std::process::Command::new("cmd.exe");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(&params);
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    {
        let _ = params;
        cmd.arg("/c")
            .arg(&bat_path)
            .arg(parent_pid.to_string())
            .arg(zip_path)
            .arg(&target_dir)
            .arg(&extract_dir)
            .arg(&app_dir);
    }
    cmd.spawn().map_err(|e| {
        let _ = fs::remove_file(&bat_path);
        format!("无法启动外部升级进程 (cmd.exe): {e}")
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compare_semver() {
        assert_eq!(compare_semver("1.3.2", "v2.0.0"), std::cmp::Ordering::Less);
        assert_eq!(compare_semver("v2.0.0", "2.0.0"), std::cmp::Ordering::Equal);
        assert_eq!(
            compare_semver("2.1.0", "2.0.9"),
            std::cmp::Ordering::Greater
        );
    }

    #[test]
    fn test_parse_version_json() {
        let up_to_date = r#"{"version":"2.0.0","tagName":"v2.0.0"}"#;
        assert!(matches!(
            parse_version_json(up_to_date, "2.0.0"),
            Ok(CheckOutcome::UpToDate)
        ));

        let newer = r#"{
            "version": "2.1.0",
            "tagName": "v2.1.0",
            "zipName": "scrshot-v2.1.0-windows-x64.zip",
            "zipUrl": "https://example.com/v2.1.0.zip",
            "sizeBytes": 123456,
            "notes": "测试更新日志"
        }"#;
        match parse_version_json(newer, "2.0.0") {
            Ok(CheckOutcome::UpdateAvailable(info)) => {
                assert_eq!(info.version, "2.1.0");
                assert_eq!(info.tag_name, "v2.1.0");
                assert_eq!(info.asset_name, "scrshot-v2.1.0-windows-x64.zip");
                assert_eq!(info.download_url, "https://example.com/v2.1.0.zip");
                assert_eq!(info.size_bytes, 123456);
                assert_eq!(info.release_notes, "测试更新日志");
                assert!(info.has_update);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let fallback = "\u{feff}{\"version\":\"2.2.0\"}";
        match parse_version_json(fallback, "2.0.0") {
            Ok(CheckOutcome::UpdateAvailable(info)) => {
                assert_eq!(info.tag_name, "v2.2.0");
                assert_eq!(info.asset_name, "scrshot-v2.2.0-windows-x64.zip");
                assert_eq!(
                    info.download_url,
                    "https://github.com/CnRuQi/Scrshot/releases/download/v2.2.0/scrshot-v2.2.0-windows-x64.zip"
                );
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn test_extract_tag_from_release_url() {
        assert_eq!(
            extract_tag_from_release_url("https://github.com/CnRuQi/Scrshot/releases/tag/v2.0.0"),
            Some("v2.0.0".into())
        );
        assert_eq!(
            extract_tag_from_release_url(
                "https://github.com/CnRuQi/Scrshot/releases/tag/v2.0.1/?ref=1"
            ),
            Some("v2.0.1".into())
        );
        assert_eq!(
            extract_tag_from_release_url(
                "https://github.com/CnRuQi/Scrshot/releases/tag/v2.1.0#notes"
            ),
            Some("v2.1.0".into())
        );
        assert_eq!(
            extract_tag_from_release_url("https://github.com/CnRuQi/Scrshot/releases"),
            None
        );
    }

    #[test]
    fn test_malformed_version_json() {
        assert!(parse_version_json("{not json", "2.0.0").is_err());
        assert!(parse_version_json("{}", "2.0.0").is_err());
        assert!(parse_version_json(r#"{"version":""}"#, "2.0.0").is_err());
    }

    #[test]
    fn test_version_json_sha256_and_hash_helpers() {
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(normalize_sha256(hash), Some(hash.to_string()));
        assert_eq!(
            normalize_sha256(&format!("sha256:{}", hash.to_ascii_uppercase())),
            Some(hash.to_string())
        );
        assert_eq!(normalize_sha256("not-a-hash"), None);

        let newer = format!(
            r#"{{"version":"2.1.10","tagName":"v2.1.10","sizeBytes":10,"sha256":"sha256:{hash}"}}"#
        );
        match parse_version_json(&newer, "2.0.0") {
            Ok(CheckOutcome::UpdateAvailable(info)) => assert_eq!(info.sha256, hash),
            other => panic!("unexpected: {other:?}"),
        }
        let bad = r#"{"version":"2.1.10","sha256":"xyz"}"#;
        assert!(parse_version_json(bad, "2.0.0").is_err());

        let tmp = std::env::temp_dir().join(format!("scrshot_sha_{}.txt", std::process::id()));
        std::fs::write(&tmp, b"abc").unwrap();
        assert_eq!(sha256_file_hex(&tmp).as_deref(), Some(hash));
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn test_build_tag_version_json_url() {
        assert_eq!(
            build_tag_version_json_url("v2.0.2"),
            "https://github.com/CnRuQi/Scrshot/releases/download/v2.0.2/version.json"
        );
    }

    #[test]
    fn test_updater_batch_script_has_bounded_wait_and_exact_path_cleanup() {
        let bat = generate_updater_batch_script();
        assert!(bat.contains("WAIT_COUNT"));
        assert!(bat.contains("geq 5"));
        assert!(bat.contains("SCRSHOT_TARGET_EXE"));
        assert!(bat.contains("GEQ 8"));
        assert!(bat.contains("copy /Y"));
        assert!(!bat.to_ascii_lowercase().contains("taskkill /im"));
        assert!(bat.contains("OLD_DIR"));
        assert!(bat.contains("CurrentVersion\\Run"));
        // Updater must never request administrator elevation.
        assert!(!bat.to_ascii_lowercase().contains("runas"));
        assert!(!bat.contains("ShellExecuteEx"));
    }

    #[test]
    fn test_format_updater_cmd_raw_arg() {
        let raw = format_updater_cmd_raw_arg(
            Path::new(r"C:\Temp Dir\updater.bat"),
            4321,
            Path::new(r"C:\Temp Dir\scrshot update.zip"),
            Path::new(r"C:\Users\me\AppData\Local\Programs\Scrshot"),
            Path::new(r"C:\Temp Dir\unpack dir"),
            Path::new(r"D:\Program Files\Scrshot"),
        );
        assert_eq!(
            raw,
            r#"/c ""C:\Temp Dir\updater.bat" 4321 "C:\Temp Dir\scrshot update.zip" "C:\Users\me\AppData\Local\Programs\Scrshot" "C:\Temp Dir\unpack dir" "D:\Program Files\Scrshot"""#
        );
    }

    #[test]
    fn test_select_update_target_dir_non_admin_migration() {
        let old_dir = PathBuf::from(r"D:\Program Files\Scrshot");
        let local = Some(PathBuf::from(r"C:\Users\u\AppData\Local"));
        // Writable dir -> in-place update (migrated = false)
        let (t1, m1) = select_update_target_dir(&old_dir, true, local.clone());
        assert!(!m1 && t1 == old_dir);
        // Unwritable dir -> %LOCALAPPDATA%\Programs\Scrshot (migrated = true)
        let (t2, m2) = select_update_target_dir(&old_dir, false, local);
        assert!(m2);
        assert_eq!(
            t2,
            PathBuf::from(r"C:\Users\u\AppData\Local\Programs\Scrshot")
        );
    }

    #[test]
    #[ignore]
    fn test_live_check_for_updates_cdn() {
        let outcome = check_for_updates(&AppConfig::default());
        assert!(
            matches!(outcome, Ok(CheckOutcome::UpToDate)),
            "expected Ok(UpToDate), got: {outcome:?}"
        );
    }
}
