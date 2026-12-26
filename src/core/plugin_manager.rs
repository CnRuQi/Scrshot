use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::config::{AppConfig, APP_VERSION};
use super::formula::{find_file_recursive, run_command_with_timeout, sanitize_filename_token, TempFileGuard};
use super::paths::{exe_dir, plugins_root_dir, temp_dir};
use super::proxy::build_ureq_agent;

const MAX_ZIP_ENTRIES: usize = 4096;
const MAX_SINGLE_FILE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_TOTAL_EXTRACTED_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_PLUGIN_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginStatus {
    NotInstalled,
    Downloading,
    Extracting,
    Installed,
    Failed,
}

#[derive(Debug, Clone)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub size_display: String,
    pub size_bytes: u64,
    pub download_url: String,
    pub install_subdir: String,
    pub check_relative_file: String,
    pub status: PluginStatus,
    pub status_message: String,
    pub progress_percent: i32,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_mbs: f64,
}

pub fn default_catalog() -> Vec<PluginInfo> {
    let mut list = vec![
        PluginInfo {
            id: "rapidocr-engine".into(),
            name: "RapidOCR 高精度离线文字识别引擎".into(),
            category: "文字识别".into(),
            description: "基于 ONNX Runtime 与 PaddleOCR 的纯本地高精度离线文字识别引擎，支持中英文排版、旋转方向纠正与精准坐标提取。".into(),
            size_display: "74 MB".into(),
            size_bytes: 77_699_733,
            download_url: "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-rapidocr-engine.zip".into(),
            install_subdir: "plugins/ocr".into(),
            check_relative_file: "RapidOCR-json.exe".into(),
            status: PluginStatus::NotInstalled,
            status_message: "未安装".into(),
            progress_percent: 0,
            downloaded_bytes: 0,
            total_bytes: 77_699_733,
            speed_mbs: 0.0,
        },
        PluginInfo {
            id: "translation-en-zh".into(),
            name: "离线中英双向神经网络翻译扩展包".into(),
            category: "离线翻译".into(),
            description: "基于轻量级神经网络翻译模型，提供中英双向高精度、毫秒级出字的纯本地翻译能力。0 联网请求，商业机密与私有代码 100% 隐私安全。".into(),
            size_display: "45 KB".into(),
            size_bytes: 46_035,
            download_url: "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-translation-en-zh.zip".into(),
            install_subdir: "plugins/translation".into(),
            check_relative_file: "translator-engine.exe".into(),
            status: PluginStatus::NotInstalled,
            status_message: "未安装".into(),
            progress_percent: 0,
            downloaded_bytes: 0,
            total_bytes: 46_035,
            speed_mbs: 0.0,
        },
        PluginInfo {
            id: "gif-recorder".into(),
            name: "GIF 动态高帧率录屏扩展包".into(),
            category: "录屏扩展".into(),
            description: "为 Scrshot 扩展区域/全屏动态 GIF 高速录制功能，支持自定义帧率、框选录制与动图导出。".into(),
            size_display: "16 KB".into(),
            size_bytes: 16_328,
            download_url: "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-gif-recorder.zip".into(),
            install_subdir: "plugins/recorder".into(),
            check_relative_file: "gif-recorder.exe".into(),
            status: PluginStatus::NotInstalled,
            status_message: "未安装".into(),
            progress_percent: 0,
            downloaded_bytes: 0,
            total_bytes: 16_328,
            speed_mbs: 0.0,
        },
        PluginInfo {
            id: "latex-ocr-engine".into(),
            name: "RapidLaTeXOCR 离线数学公式识别引擎".into(),
            category: "公式识别".into(),
            description: "纯本地离线数学公式识别引擎，支持分式、根号、微积分、矩阵等结构化公式提取并输出 LaTeX 与 MathML 代码，断网可用，0 联网隐私保护。".into(),
            size_display: "157 MB".into(),
            size_bytes: 164_191_100,
            download_url: "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-latex-ocr.zip".into(),
            install_subdir: "plugins/latex_ocr".into(),
            check_relative_file: "rapid_latex_ocr.exe".into(),
            status: PluginStatus::NotInstalled,
            status_message: "未安装".into(),
            progress_percent: 0,
            downloaded_bytes: 0,
            total_bytes: 164_191_100,
            speed_mbs: 0.0,
        },
    ];
    for p in &mut list {
        refresh_single_status(p);
    }
    list
}

pub fn refresh_single_status(info: &mut PluginInfo) {
    let app = exe_dir();
    let target_dir = app.join(&info.install_subdir);
    let target_file = target_dir.join(&info.check_relative_file);

    let installed = match info.id.as_str() {
        "translation-en-zh" => {
            target_file.is_file()
                || app.join("plugins/scrshot-plugin-translation-en-zh/translator-engine.exe").is_file()
                || target_dir.join("offline-translator.exe").is_file()
                || target_dir.join("ctranslate2-runner.exe").is_file()
                || target_dir.join("models").is_dir()
                || find_file_recursive(&plugins_root_dir(), &["translator-engine.exe", "offline-translator.exe", "ctranslate2-runner.exe"]).is_some()
        }
        "rapidocr-engine" => {
            target_file.is_file()
                || app.join("plugins/scrshot-plugin-rapidocr-engine/RapidOCR-json.exe").is_file()
                || app.join("plugins/ocr/RapidOCR-json.exe").is_file()
                || app.join("rapidocr/RapidOCR-json.exe").is_file()
                || find_file_recursive(&plugins_root_dir(), &["RapidOCR-json.exe", "rapidocr.exe"]).is_some()
        }
        "latex-ocr-engine" => {
            target_file.is_file()
                || app.join("plugins/scrshot-plugin-latex-ocr/rapid_latex_ocr.exe").is_file()
                || app.join("plugins/latex_ocr/rapid_latex_ocr.exe").is_file()
                || app.join("plugins/latex_ocr/latex_ocr.exe").is_file()
                || find_file_recursive(&plugins_root_dir(), &["rapid_latex_ocr.exe", "latex_ocr.exe", "latex-ocr.exe"]).is_some()
        }
        _ => {
            target_file.is_file()
                || target_file.is_dir()
                || app.join("plugins/scrshot-plugin-gif-recorder/gif-recorder.exe").is_file()
                || app.join("plugins/recorder/gif-recorder.exe").is_file()
                || find_file_recursive(&plugins_root_dir(), &[info.check_relative_file.as_str()]).is_some()
        }
    };

    if installed {
        info.status = PluginStatus::Installed;
        info.status_message = "已安装并就绪".into();
        info.progress_percent = 100;
    } else {
        info.status = PluginStatus::NotInstalled;
        info.status_message = "未安装".into();
        info.progress_percent = 0;
    }
}

fn is_safe_zip_rel_path(raw_name: &str, enclosed: Option<&Path>) -> bool {
    if raw_name.is_empty()
        || raw_name.contains('\0')
        || raw_name.contains(':')
        || raw_name.starts_with('/')
        || raw_name.starts_with('\\')
    {
        return false;
    }
    let Some(rel) = enclosed else {
        return false;
    };
    for comp in rel.components() {
        match comp {
            Component::Normal(s) => {
                if s.to_string_lossy().contains(':') {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

enum ExtractError {
    Security(String),
    Unsupported(String),
    Io(String),
}

pub fn extract_zip_archive(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建目标目录失败: {e}"))?;

    // Primary: pure Rust zip extractor (with Zip Slip, symlink, entry-count, and zip-bomb guards)
    let rust_res = (|| -> Result<(), ExtractError> {
        let file = File::open(zip_path).map_err(|e| ExtractError::Io(e.to_string()))?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| match e {
            zip::result::ZipError::UnsupportedArchive(msg) => ExtractError::Unsupported(msg.to_string()),
            other => ExtractError::Io(other.to_string()),
        })?;
        if archive.len() > MAX_ZIP_ENTRIES {
            return Err(ExtractError::Security(format!(
                "压缩包条目数量超过安全上限 ({MAX_ZIP_ENTRIES})"
            )));
        }

        let mut total_extracted = 0u64;
        for i in 0..archive.len() {
            let entry = archive.by_index(i).map_err(|e| match e {
                zip::result::ZipError::UnsupportedArchive(msg) => ExtractError::Unsupported(msg.to_string()),
                other => ExtractError::Io(other.to_string()),
            })?;
            if entry
                .unix_mode()
                .is_some_and(|m| (m & 0o170000) == 0o120000)
            {
                return Err(ExtractError::Security("压缩包包含非法符号链接".into()));
            }
            let enclosed = entry.enclosed_name();
            if !is_safe_zip_rel_path(entry.name(), enclosed.as_deref()) {
                return Err(ExtractError::Security("压缩包包含非法路径 (已拦截 Zip Slip)".into()));
            }
            let Some(rel) = enclosed else {
                return Err(ExtractError::Security("压缩包包含非法路径 (已拦截 Zip Slip)".into()));
            };
            let out_path = dest_dir.join(rel);
            if entry.is_dir() {
                fs::create_dir_all(&out_path).map_err(|e| ExtractError::Io(e.to_string()))?;
            } else {
                if let Some(parent) = out_path.parent() {
                    fs::create_dir_all(parent).map_err(|e| ExtractError::Io(e.to_string()))?;
                }
                let remaining = MAX_TOTAL_EXTRACTED_BYTES.saturating_sub(total_extracted);
                let file_limit = remaining.min(MAX_SINGLE_FILE_BYTES);
                if file_limit == 0 {
                    return Err(ExtractError::Security("压缩包解压体积超过安全上限".into()));
                }
                let mut out_file = File::create(&out_path).map_err(|e| ExtractError::Io(e.to_string()))?;
                let mut limited = entry.take(file_limit.saturating_add(1));
                let copied = io::copy(&mut limited, &mut out_file).map_err(|e| {
                    let _ = fs::remove_file(&out_path);
                    ExtractError::Io(e.to_string())
                })?;
                if copied > file_limit {
                    drop(out_file);
                    let _ = fs::remove_file(&out_path);
                    return Err(ExtractError::Security("压缩包解压体积超过安全上限".into()));
                }
                total_extracted = total_extracted.saturating_add(copied);
            }
        }
        Ok(())
    })();

    let err_msg = match rust_res {
        Ok(()) => return Ok(()),
        Err(ExtractError::Security(msg)) => return Err(msg),
        Err(ExtractError::Io(msg)) => return Err(msg),
        Err(ExtractError::Unsupported(msg)) => msg,
    };

    // Fallback: Windows built-in bsdtar ONLY for unsupported archive formats, after listing check
    let mut list_cmd = Command::new("tar.exe");
    list_cmd.args(["-tf"]).arg(zip_path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        list_cmd.creation_flags(0x0800_0000);
    }
    let list_out = run_command_with_timeout(&mut list_cmd, Duration::from_secs(15), 2 * 1024 * 1024, 256 * 1024)
        .map_err(|(_, e)| format!("{err_msg} (tar 预检失败: {e})"))?;
    if !list_out.success {
        return Err(err_msg);
    }
    let listing = String::from_utf8_lossy(&list_out.stdout);
    let mut count = 0usize;
    for raw_line in listing.lines() {
        let entry = raw_line.trim_end_matches('\r');
        if entry.is_empty() {
            continue;
        }
        count += 1;
        if count > MAX_ZIP_ENTRIES {
            return Err(format!("压缩包条目数量超过安全上限 ({MAX_ZIP_ENTRIES})"));
        }
        if !is_safe_zip_rel_path(entry, Some(Path::new(entry))) {
            return Err("压缩包包含非法路径 (已拦截 Zip Slip)".into());
        }
    }

    let mut cmd = Command::new("tar.exe");
    cmd.args(["-xf"]).arg(zip_path).arg("-C").arg(dest_dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    if let Ok(out) = run_command_with_timeout(&mut cmd, Duration::from_secs(60), 512 * 1024, 512 * 1024) {
        if out.success {
            return Ok(());
        }
    }
    Err(err_msg)
}

pub fn download_and_install_plugin<F>(
    plugin: &PluginInfo,
    cfg: &AppConfig,
    cancel: Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(PluginStatus, i32, u64, u64, f64, &str),
{
    let url = plugin.download_url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("插件下载地址无效".into());
    }
    let safe_id = sanitize_filename_token(&plugin.id, "plugin");
    let temp_zip = temp_dir().join(format!("scrshot_plugin_{safe_id}_{}.zip", std::process::id()));
    let _ = fs::remove_file(&temp_zip);
    let _temp_guard = TempFileGuard(temp_zip.clone());
    on_progress(PluginStatus::Downloading, 0, 0, plugin.size_bytes, 0.0, "正在建立高速连接...");

    let agent = build_ureq_agent(cfg, 60);
    let resp = agent
        .get(url)
        .set("User-Agent", &format!("Scrshot-App/{APP_VERSION} (Windows x64)"))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => "下载失败 (HTTP 404): 远端 Releases 尚未上传该扩展包".to_string(),
            ureq::Error::Status(code, _) => format!("下载异常: HTTP {code}"),
            other => format!("网络连接受限: {other} (请检查网络或在设置中配置代理)"),
        })?;

    let total = resp
        .header("content-length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(plugin.size_bytes);

    let mut file = File::create(&temp_zip).map_err(|e| format!("无法创建临时下载文件: {e}"))?;
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 32 * 1024];
    let mut downloaded = 0u64;
    let mut last_bytes = 0u64;
    let mut speed_t = Instant::now();
    let mut speed_mbs = 0.0;
    let mut last_data_t = Instant::now();

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消下载".into());
        }
        let n = reader.read(&mut buf).map_err(|e| {
            if last_data_t.elapsed() >= Duration::from_secs(58) {
                "下载连接超时 (60秒无响应)，请重新点击重试".to_string()
            } else {
                format!("下载中断: {e}")
            }
        })?;
        if n == 0 {
            break;
        }
        downloaded = downloaded.saturating_add(n as u64);
        if downloaded > MAX_PLUGIN_DOWNLOAD_BYTES {
            return Err("下载文件超过安全大小上限".into());
        }
        last_data_t = Instant::now();
        file.write_all(&buf[..n]).map_err(|e| format!("写入临时文件失败: {e}"))?;

        let elapsed = speed_t.elapsed();
        if elapsed >= Duration::from_millis(250) {
            let delta = downloaded.saturating_sub(last_bytes);
            speed_mbs = (delta as f64 / (1024.0 * 1024.0)) / elapsed.as_secs_f64().max(1e-6);
            speed_t = Instant::now();
            last_bytes = downloaded;
            let pct = if total > 0 {
                ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 99.0) as i32
            } else {
                0
            };
            on_progress(
                PluginStatus::Downloading,
                pct,
                downloaded,
                total,
                speed_mbs,
                "正在下载...",
            );
        }
    }
    file.flush().map_err(|e| format!("刷新临时文件失败: {e}"))?;
    drop(file);

    on_progress(PluginStatus::Extracting, 100, downloaded, total, speed_mbs, "下载完成，正在自动解压部署中...");
    let dest_dir = exe_dir().join(&plugin.install_subdir);
    extract_zip_archive(&temp_zip, &dest_dir)?;

    let mut check = plugin.clone();
    refresh_single_status(&mut check);
    if check.status != PluginStatus::Installed {
        return Err("解压完成但未检测到插件核心文件，请检查压缩包内容".into());
    }
    Ok(())
}

pub fn install_from_local_zip(zip_path: &Path) -> Result<Option<String>, String> {
    if !zip_path.is_file() {
        return Err("选择的 ZIP 文件不存在".into());
    }
    let fname = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    // Note: check latex BEFORE ocr
    let target_id = if fname.contains("latex") {
        Some("latex-ocr-engine")
    } else if fname.contains("trans") {
        Some("translation-en-zh")
    } else if fname.contains("gif") || fname.contains("record") {
        Some("gif-recorder")
    } else if fname.contains("ocr") || fname.contains("rapidocr") {
        Some("rapidocr-engine")
    } else {
        None
    };

    let catalog = default_catalog();
    if let Some(id) = target_id {
        if let Some(mut info) = catalog.into_iter().find(|p| p.id == id) {
            let dest = exe_dir().join(&info.install_subdir);
            extract_zip_archive(zip_path, &dest)?;
            refresh_single_status(&mut info);
            if info.status != PluginStatus::Installed {
                return Err("压缩包已解压，但未检测到对应插件核心文件".into());
            }
            return Ok(Some(info.id));
        }
    }
    let dest = plugins_root_dir();
    extract_zip_archive(zip_path, &dest)?;
    Ok(None)
}

pub fn uninstall_plugin(id: &str) -> Result<(), String> {
    let app = exe_dir();
    match id {
        "translation-en-zh" => {
            let dir = app.join("plugins/translation");
            let _ = fs::remove_dir_all(dir.join("models"));
            for f in ["translator-engine.exe", "offline-translator.exe", "ctranslate2-runner.exe", "config.json"] {
                let _ = fs::remove_file(dir.join(f));
            }
        }
        "rapidocr-engine" => {
            for base in [app.join("plugins/ocr"), app.join("rapidocr")] {
                for f in ["RapidOCR-json.exe", "rapidocr.exe"] {
                    let _ = fs::remove_file(base.join(f));
                }
            }
        }
        _ => {
            let catalog = default_catalog();
            if let Some(info) = catalog.into_iter().find(|p| p.id == id) {
                let p = app.join(&info.install_subdir).join(&info.check_relative_file);
                if p.is_dir() {
                    let _ = fs::remove_dir_all(p);
                } else {
                    let _ = fs::remove_file(p);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zip_slip_guard() {
        assert!(!is_safe_zip_rel_path("../evil.exe", Some(Path::new("../evil.exe"))));
        assert!(!is_safe_zip_rel_path("..\\evil.exe", Some(Path::new("..\\evil.exe"))));
        assert!(!is_safe_zip_rel_path("/abs/evil.exe", Some(Path::new("/abs/evil.exe"))));
        assert!(!is_safe_zip_rel_path("C:\\evil.exe", Some(Path::new("C:\\evil.exe"))));
        assert!(!is_safe_zip_rel_path("ok.exe:ads", Some(Path::new("ok.exe:ads"))));
        assert!(!is_safe_zip_rel_path("foo.exe", None));
        assert!(is_safe_zip_rel_path("sub/ok.exe", Some(Path::new("sub/ok.exe"))));

        let tmp = temp_dir().join(format!("scrshot_zipslip_{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp);
        let zip_path = tmp.join("evil.zip");
        let dest = tmp.join("dest");
        if let Ok(f) = File::create(&zip_path) {
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            if zw.start_file("../escape.txt", opts).is_ok() {
                let _ = zw.write_all(b"boom");
            }
            let _ = zw.finish();
            assert!(extract_zip_archive(&zip_path, &dest).is_err());
            assert!(!tmp.join("escape.txt").exists());
        }
        let _ = fs::remove_dir_all(&tmp);
    }
}
