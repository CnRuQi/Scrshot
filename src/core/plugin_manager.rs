use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::config::{AppConfig, APP_VERSION};
use super::formula::{find_file_recursive, sanitize_filename_token};
use super::paths::{exe_dir, plugin_search_roots, plugins_root_dir, temp_dir, TempFileGuard};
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
            install_subdir: "ocr".into(),
            check_relative_file: "RapidOCR-json.exe".into(),
            status: PluginStatus::NotInstalled,
            status_message: "未安装".into(),
            progress_percent: 0,
        },
        PluginInfo {
            id: "translation-en-zh".into(),
            name: "离线中英双向神经网络翻译扩展包".into(),
            category: "离线翻译".into(),
            description: "基于 CTranslate2 int8 量化神经网络翻译引擎与 Argos 中英双向模型，提供纯本地高精度离线互译。0 联网请求，商业机密与私有代码 100% 隐私安全。".into(),
            size_display: "181 MB".into(),
            size_bytes: 189_999_215,
            download_url: "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-translation-en-zh.zip".into(),
            install_subdir: "translation".into(),
            check_relative_file: "translator-engine.exe".into(),
            status: PluginStatus::NotInstalled,
            status_message: "未安装".into(),
            progress_percent: 0,
        },
        PluginInfo {
            id: "latex-ocr-engine".into(),
            name: "RapidLaTeXOCR 离线数学公式识别引擎".into(),
            category: "公式识别".into(),
            description: "纯本地离线数学公式识别引擎，支持分式、根号、微积分、矩阵等结构化公式提取并输出 LaTeX 与 MathML 代码，断网可用，0 联网隐私保护。".into(),
            size_display: "157 MB".into(),
            size_bytes: 164_191_100,
            download_url: "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-latex-ocr.zip".into(),
            install_subdir: "latex_ocr".into(),
            check_relative_file: "rapid_latex_ocr.exe".into(),
            status: PluginStatus::NotInstalled,
            status_message: "未安装".into(),
            progress_percent: 0,
        },
    ];
    for p in &mut list {
        refresh_single_status(p);
    }
    list
}

fn plugin_exe_targets(id: &str) -> &'static [&'static str] {
    match id {
        "translation-en-zh" => &[
            "translator-engine.exe",
            "offline-translator.exe",
            "ctranslate2-runner.exe",
            "marian-cli.exe",
        ],
        "rapidocr-engine" => &["RapidOCR-json.exe", "rapidocr.exe"],
        "latex-ocr-engine" => &["rapid_latex_ocr.exe", "latex_ocr.exe", "latex-ocr.exe"],
        _ => &[],
    }
}

fn plugin_legacy_dirs(id: &str) -> &'static [&'static str] {
    match id {
        "translation-en-zh" => &["translation", "scrshot-plugin-translation-en-zh"],
        "rapidocr-engine" => &["ocr", "rapidocr", "scrshot-plugin-rapidocr-engine"],
        "latex-ocr-engine" => &["latex_ocr", "scrshot-plugin-latex-ocr"],
        _ => &[],
    }
}

fn is_plugin_installed_in_roots(info: &PluginInfo, roots: &[PathBuf]) -> bool {
    let targets = plugin_exe_targets(&info.id);
    let is_valid = |p: &Path| {
        p.is_file()
            && (info.id != "translation-en-zh"
                || crate::core::translation::has_valid_translation_models(p))
    };
    for root in roots {
        let target_dir = root.join(&info.install_subdir);
        if is_valid(&target_dir.join(&info.check_relative_file)) {
            return true;
        }
        for sub in plugin_legacy_dirs(&info.id) {
            let d = root.join(sub);
            for t in targets {
                if is_valid(&d.join(t)) {
                    return true;
                }
            }
        }
        if !targets.is_empty()
            && find_file_recursive(root, targets).is_some_and(|p| is_valid(&p))
        {
            return true;
        }
    }
    false
}

pub fn refresh_single_status(info: &mut PluginInfo) {
    let mut roots = plugin_search_roots();
    let app_rapid = exe_dir().join("rapidocr");
    if info.id == "rapidocr-engine" && app_rapid.is_dir() && !roots.contains(&app_rapid) {
        roots.push(app_rapid);
    }

    if is_plugin_installed_in_roots(info, &roots) {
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

fn extract_zip_archive(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建插件目录失败: {e}"))?;
    let file = File::open(zip_path).map_err(|e| format!("打开插件压缩包失败: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("读取压缩包失败: {e}"))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!("压缩包条目数量超过安全上限 ({MAX_ZIP_ENTRIES})"));
    }

    let mut total_extracted = 0u64;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("解析压缩包条目失败: {e}"))?;
        let raw_name = entry.name().to_string();
        if !is_safe_zip_rel_path(&raw_name, entry.enclosed_name().as_deref()) {
            return Err("压缩包包含非法路径 (已拦截 Zip Slip)".into());
        }
        let Some(rel_path) = entry.enclosed_name() else {
            return Err("压缩包包含非法路径 (已拦截 Zip Slip)".into());
        };
        let mode = entry.unix_mode().unwrap_or(0);
        if (mode & 0o170000) == 0o120000 {
            return Err("压缩包包含符号链接 (已拦截)".into());
        }
        if entry.is_dir() {
            let out_dir = dest_dir.join(rel_path);
            fs::create_dir_all(&out_dir).map_err(|e| format!("创建子目录失败: {e}"))?;
            continue;
        }
        if entry.size() > MAX_SINGLE_FILE_BYTES {
            return Err("压缩包内单个文件超出安全大小上限".into());
        }
        let out_path = dest_dir.join(rel_path);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建父目录失败: {e}"))?;
        }
        let mut outfile =
            File::create(&out_path).map_err(|e| format!("创建解压目标文件失败: {e}"))?;
        let mut limited = entry.take(MAX_SINGLE_FILE_BYTES + 1);
        let copied = io::copy(&mut limited, &mut outfile)
            .map_err(|e| format!("写入解压文件失败: {e}"))?;
        if copied > MAX_SINGLE_FILE_BYTES {
            let _ = fs::remove_file(&out_path);
            return Err("压缩包内单个文件超出安全大小上限".into());
        }
        total_extracted = total_extracted.saturating_add(copied);
        if total_extracted > MAX_TOTAL_EXTRACTED_BYTES {
            let _ = fs::remove_file(&out_path);
            return Err("压缩包总解压体积超出安全上限".into());
        }
    }
    Ok(())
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
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_zip = temp_dir().join(format!(
        "scrshot_plugin_{safe_id}_{}_{stamp}.zip",
        std::process::id()
    ));
    let _ = fs::remove_file(&temp_zip);
    let _temp_guard = TempFileGuard::from_path(temp_zip.clone());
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
    let dest_dir = plugins_root_dir().join(&plugin.install_subdir);
    extract_zip_archive(&temp_zip, &dest_dir)?;

    let mut check = plugin.clone();
    refresh_single_status(&mut check);
    if check.status != PluginStatus::Installed {
        return Err("解压完成但未检测到插件核心文件，请检查压缩包内容".into());
    }
    Ok(())
}

pub(crate) fn classify_plugin_zip_name(file_name: &str) -> Option<&'static str> {
    let fname = file_name.to_ascii_lowercase();
    // Check latex BEFORE ocr
    if fname.contains("latex") {
        Some("latex-ocr-engine")
    } else if fname.contains("trans") {
        Some("translation-en-zh")
    } else if fname.contains("ocr") || fname.contains("rapidocr") {
        Some("rapidocr-engine")
    } else {
        None
    }
}

pub fn install_from_local_zip(zip_path: &Path) -> Result<Option<String>, String> {
    if !zip_path.is_file() {
        return Err("选择的 ZIP 文件不存在".into());
    }
    let fname = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let target_id = classify_plugin_zip_name(fname);

    let catalog = default_catalog();
    if let Some(id) = target_id {
        if let Some(mut info) = catalog.into_iter().find(|p| p.id == id) {
            let dest = plugins_root_dir().join(&info.install_subdir);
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

fn uninstall_plugin_in_root(id: &str, plugins_root: &Path) -> Result<(), String> {
    let mut errors = Vec::new();
    for sub in plugin_legacy_dirs(id) {
        let dir = plugins_root.join(sub);
        if dir.exists() {
            if let Err(e) = fs::remove_dir_all(&dir) {
                errors.push(format!("删除 {} 失败: {e}", dir.display()));
            }
        }
    }
    let targets = plugin_exe_targets(id);
    if !targets.is_empty() {
        // Guard against nested copies installed under an arbitrary subdir inside plugins_root
        for _ in 0..8 {
            let Some(found) = find_file_recursive(plugins_root, targets) else {
                break;
            };
            let parent = found.parent().unwrap_or(plugins_root);
            if parent != plugins_root && parent.starts_with(plugins_root) {
                if let Err(e) = fs::remove_dir_all(parent) {
                    errors.push(format!("删除 {} 失败: {e}", parent.display()));
                    break;
                }
            } else if let Err(e) = fs::remove_file(&found) {
                errors.push(format!("删除 {} 失败: {e}", found.display()));
                break;
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

pub fn uninstall_plugin(id: &str) -> Result<(), String> {
    let mut errors = Vec::new();
    for root in plugin_search_roots() {
        if let Err(e) = uninstall_plugin_in_root(id, &root) {
            errors.push(e);
        }
    }
    if id == "rapidocr-engine" {
        let legacy_app_rapid = exe_dir().join("rapidocr");
        if legacy_app_rapid.exists() {
            if let Err(e) = fs::remove_dir_all(&legacy_app_rapid) {
                errors.push(format!("删除 {} 失败: {e}", legacy_app_rapid.display()));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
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
        let _ = fs::remove_dir_all(&tmp);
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

    #[test]
    fn test_classify_and_uninstall_nested_plugin() {
        assert_eq!(classify_plugin_zip_name("scrshot-plugin-latex-ocr.zip"), Some("latex-ocr-engine"));
        assert_eq!(classify_plugin_zip_name("scrshot-plugin-rapidocr-engine.zip"), Some("rapidocr-engine"));
        assert_eq!(classify_plugin_zip_name("scrshot-plugin-translation-en-zh.zip"), Some("translation-en-zh"));
        assert_eq!(classify_plugin_zip_name("scrshot-plugin-gif-recorder.zip"), None);

        let tmp = temp_dir().join(format!("scrshot_uninstall_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let nested = tmp.join("latex_ocr/inner/models");
        fs::create_dir_all(&nested).unwrap();
        fs::write(tmp.join("latex_ocr/inner/rapid_latex_ocr.exe"), b"exe").unwrap();
        fs::write(nested.join("model.bin"), b"weights").unwrap();
        assert!(uninstall_plugin_in_root("latex-ocr-engine", &tmp).is_ok());
        assert!(!tmp.join("latex_ocr").exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_translation_plugin_requires_real_model_weights() {
        let tmp = temp_dir().join(format!("scrshot_trans_plug_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let trans_dir = tmp.join("translation");
        fs::create_dir_all(&trans_dir).unwrap();
        fs::write(trans_dir.join("translator-engine.exe"), b"stub").unwrap();

        let info = default_catalog()
            .into_iter()
            .find(|p| p.id == "translation-en-zh")
            .unwrap();
        assert!(!is_plugin_installed_in_roots(&info, std::slice::from_ref(&tmp)));

        let model_dir = trans_dir.join("models/en-zh/model");
        fs::create_dir_all(&model_dir).unwrap();
        fs::write(model_dir.join("model.bin"), vec![0u8; 1024 * 1024]).unwrap();
        assert!(is_plugin_installed_in_roots(&info, std::slice::from_ref(&tmp)));

        let _ = fs::remove_dir_all(&tmp);
    }
}
