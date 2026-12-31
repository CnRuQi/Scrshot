use std::fs::{self, File};
#[cfg(test)]
use std::io::Write;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::config::{AppConfig, APP_VERSION};
use super::downloader::{download_file, DownloadError, DownloadOptions, DownloadPhase};
use super::formula::{find_file_recursive, sanitize_filename_token};
use super::paths::{exe_dir, plugin_search_roots, plugins_root_dir, temp_dir, TempFileGuard};

const MAX_ZIP_ENTRIES: usize = 4096;
// Bundled local-LLM translation plugin ships a ~1.8 GiB GGUF and ~1.81 GiB ZIP.
const MAX_SINGLE_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL_EXTRACTED_BYTES: u64 = 3 * 1024 * 1024 * 1024;
const MAX_PLUGIN_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;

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
    pub sha256: String,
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
            sha256: "f8d1d1cdab03303ffde4e40c31502316a031e0c08040ab3f38a40fbe175f5bd0".into(),
            install_subdir: "ocr".into(),
            check_relative_file: "RapidOCR-json.exe".into(),
            status: PluginStatus::NotInstalled,
            status_message: "未安装".into(),
            progress_percent: 0,
        },
        PluginInfo {
            id: "translation-en-zh".into(),
            name: "离线轻量大模型翻译包（Qwen3-0.6B）".into(),
            category: "离线翻译".into(),
            description: "内置 Qwen3-0.6B（Q4_K_M GGUF）与 llama.cpp CPU 推理运行时，体积精简、秒级响应，支持中、英、日、韩、俄、法、德七语互译。专业提示词配合路径/URL/版本号占位保护，自动识别源语言并跳过已是目标语言的文本，0 联网请求。".into(),
            size_display: "399 MB".into(),
            size_bytes: 417_925_316,
            download_url: "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-translation-en-zh.zip".into(),
            sha256: "0ee14ccccc8d7c628f05288d6cb9e06e648ee32aa9ae46b4f6360b38f4d41e6c".into(),
            install_subdir: "translation".into(),
            check_relative_file: "llama/llama-server.exe".into(),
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
            sha256: "87416001e542be8e469d93ec9d23e1372b83a8a8b2f2d9476029493b0789947d".into(),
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
            "llama-server.exe",
            "llama-completion.exe",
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
    if info.id == "translation-en-zh" {
        // The catalog now points at the Qwen3-0.6B llama.cpp bundle; legacy Argos-only
        // installs must show as upgradable instead of falsely appearing up to date.
        return roots.iter().any(|root| {
            plugin_legacy_dirs(&info.id)
                .iter()
                .any(|sub| crate::core::translation::has_local_llm_plugin(&root.join(sub)))
        });
    }
    let targets = plugin_exe_targets(&info.id);
    let is_valid = |p: &Path| p.is_file();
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
        if !targets.is_empty() && find_file_recursive(root, targets).is_some_and(|p| is_valid(&p)) {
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
    let mut created_files: Vec<PathBuf> = Vec::new();
    let res: Result<(), String> = (|| {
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
            let existed_before = out_path.exists();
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
            if !existed_before {
                created_files.push(out_path);
            }
        }
        Ok(())
    })();
    if let Err(err) = res {
        // Roll back newly written files so a rejected archive cannot leave broken partial payloads behind.
        for path in created_files.into_iter().rev() {
            let _ = fs::remove_file(path);
        }
        return Err(err);
    }
    Ok(())
}

fn verify_plugin_checksum(zip_path: &Path, expected_sha256: &str) -> Result<(), String> {
    let Some(expected) = crate::core::updater::normalize_sha256(expected_sha256) else {
        let _ = fs::remove_file(zip_path);
        return Err("插件目录缺少有效的 SHA-256 校验值，已中止安装".into());
    };
    match crate::core::updater::sha256_file_hex(zip_path) {
        Some(actual) if actual == expected => Ok(()),
        _ => {
            let _ = fs::remove_file(zip_path);
            Err("插件包 SHA-256 校验失败，安装已中止（远端文件可能已更新或下载损坏）".into())
        }
    }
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
    if !url.starts_with("https://") {
        return Err("插件下载地址无效（仅支持 HTTPS）".into());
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
    on_progress(
        PluginStatus::Downloading,
        0,
        0,
        plugin.size_bytes,
        0.0,
        "正在建立连接…",
    );

    let opts = DownloadOptions {
        url: url.to_string(),
        dest_path: temp_zip.clone(),
        expected_size: plugin.size_bytes,
        max_bytes: MAX_PLUGIN_DOWNLOAD_BYTES,
        threads: cfg.download_threads,
        auto_reconnect: cfg.download_auto_reconnect,
        user_agent: format!("Scrshot-App/{APP_VERSION} (Windows x64)"),
        ..DownloadOptions::default()
    };

    let mut last_total = plugin.size_bytes;
    let mut last_speed = 0.0;
    let downloaded = download_file(&opts, cfg, cancel, |prog| {
        let total = if prog.total_bytes > 0 {
            prog.total_bytes
        } else {
            plugin.size_bytes
        };
        last_total = total;
        last_speed = prog.speed_mbs;
        let pct = if total > 0 {
            ((prog.downloaded_bytes as f64 / total as f64) * 100.0).clamp(0.0, 99.0) as i32
        } else {
            0
        };
        match prog.phase {
            DownloadPhase::Connecting => {
                on_progress(PluginStatus::Downloading, 0, 0, total, 0.0, "正在建立连接…");
            }
            DownloadPhase::Reconnecting => {
                on_progress(
                    PluginStatus::Downloading,
                    pct,
                    prog.downloaded_bytes,
                    total,
                    0.0,
                    &prog.message,
                );
            }
            DownloadPhase::Downloading => {
                on_progress(
                    PluginStatus::Downloading,
                    pct,
                    prog.downloaded_bytes,
                    total,
                    prog.speed_mbs,
                    &prog.message,
                );
            }
        }
    })
    .map_err(|e| match e {
        DownloadError::Cancelled => "已取消下载".to_string(),
        DownloadError::HttpStatus { code: 404, .. } => {
            "下载失败 (HTTP 404): 远端 Releases 尚未上传该扩展包".to_string()
        }
        DownloadError::HttpStatus { code, .. } => format!("下载异常: HTTP {code}"),
        DownloadError::Network(msg) => {
            format!("网络连接中断: {msg} (请检查网络或在设置中配置代理)")
        }
        other => other.to_string(),
    })?;

    // 在执行任何解压或二进制落地前校验官方目录中登记的 SHA-256。
    verify_plugin_checksum(&temp_zip, &plugin.sha256)?;

    on_progress(
        PluginStatus::Extracting,
        100,
        downloaded,
        last_total.max(downloaded),
        last_speed,
        "下载完成，正在自动解压部署中...",
    );
    let dest_dir = plugins_root_dir().join(&plugin.install_subdir);
    extract_zip_archive(&temp_zip, &dest_dir)?;

    let mut check = plugin.clone();
    refresh_single_status(&mut check);
    if check.status != PluginStatus::Installed {
        return Err("解压完成但未检测到插件核心文件，请检查压缩包内容".into());
    }
    cleanup_legacy_plugin_files(&plugin.id, &dest_dir);
    Ok(())
}

/// Remove superseded runtime files left behind when a newer plugin is extracted over
/// an older installation (for example Argos CTranslate2 files after upgrading to Qwen).
fn cleanup_legacy_plugin_files(plugin_id: &str, dest_dir: &Path) {
    if plugin_id != "translation-en-zh" || !dest_dir.is_dir() {
        return;
    }
    for name in [
        "translator-engine.exe",
        "offline-translator.exe",
        "ctranslate2-runner.exe",
        "marian-cli.exe",
    ] {
        let _ = fs::remove_file(dest_dir.join(name));
    }
    for sub in ["_internal", "models/en-zh", "models/zh-en"] {
        let dir = dest_dir.join(sub);
        if dir.is_dir() {
            let _ = fs::remove_dir_all(&dir);
        }
    }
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

/// Filename-independent fallback so renamed official plugin archives still install
/// into the correct plugin directory (the translation archive has no top-level folder).
fn classify_plugin_zip_contents(zip_path: &Path) -> Option<&'static str> {
    let file = File::open(zip_path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut names = Vec::new();
    for i in 0..archive.len().min(MAX_ZIP_ENTRIES) {
        if let Ok(entry) = archive.by_index(i) {
            names.push(entry.name().replace('\\', "/").to_ascii_lowercase());
        }
    }
    let has = |suffix: &str| {
        names
            .iter()
            .any(|n| n == suffix || n.ends_with(&format!("/{suffix}")))
    };
    if has("llama/llama-server.exe")
        || has("llama/llama-completion.exe")
        || has("translator-engine.exe")
    {
        Some("translation-en-zh")
    } else if has("rapid_latex_ocr.exe") {
        Some("latex-ocr-engine")
    } else if has("rapidocr-json.exe") || has("rapidocr.exe") {
        Some("rapidocr-engine")
    } else {
        None
    }
}

pub fn install_from_local_zip(zip_path: &Path) -> Result<Option<String>, String> {
    if !zip_path.is_file() {
        return Err("选择的 ZIP 文件不存在".into());
    }
    let fname = zip_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let target_id =
        classify_plugin_zip_name(fname).or_else(|| classify_plugin_zip_contents(zip_path));

    let catalog = default_catalog();
    if let Some(id) = target_id {
        if let Some(mut info) = catalog.into_iter().find(|p| p.id == id) {
            let dest = plugins_root_dir().join(&info.install_subdir);
            extract_zip_archive(zip_path, &dest)?;
            refresh_single_status(&mut info);
            if info.status != PluginStatus::Installed {
                return Err("压缩包已解压，但未检测到对应插件核心文件".into());
            }
            cleanup_legacy_plugin_files(&info.id, &dest);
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
        assert!(!is_safe_zip_rel_path(
            "../evil.exe",
            Some(Path::new("../evil.exe"))
        ));
        assert!(!is_safe_zip_rel_path(
            "..\\evil.exe",
            Some(Path::new("..\\evil.exe"))
        ));
        assert!(!is_safe_zip_rel_path(
            "/abs/evil.exe",
            Some(Path::new("/abs/evil.exe"))
        ));
        assert!(!is_safe_zip_rel_path(
            "C:\\evil.exe",
            Some(Path::new("C:\\evil.exe"))
        ));
        assert!(!is_safe_zip_rel_path(
            "ok.exe:ads",
            Some(Path::new("ok.exe:ads"))
        ));
        assert!(!is_safe_zip_rel_path("foo.exe", None));
        assert!(is_safe_zip_rel_path(
            "sub/ok.exe",
            Some(Path::new("sub/ok.exe"))
        ));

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
    fn test_classify_plugin_zip_contents_fallback() {
        let tmp = temp_dir().join(format!("scrshot_zip_classify_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let zpath = tmp.join("renamed.zip");
        if let Ok(f) = File::create(&zpath) {
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            let _ = zw.add_directory("llama/", opts);
            let _ = zw.start_file("llama/llama-server.exe", opts);
            let _ = zw.write_all(b"exe");
            let _ = zw.finish();
            assert_eq!(classify_plugin_zip_name("renamed.zip"), None);
            assert_eq!(
                classify_plugin_zip_contents(&zpath),
                Some("translation-en-zh")
            );
        }
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_classify_and_uninstall_nested_plugin() {
        assert_eq!(
            classify_plugin_zip_name("scrshot-plugin-latex-ocr.zip"),
            Some("latex-ocr-engine")
        );
        assert_eq!(
            classify_plugin_zip_name("scrshot-plugin-rapidocr-engine.zip"),
            Some("rapidocr-engine")
        );
        assert_eq!(
            classify_plugin_zip_name("scrshot-plugin-translation-en-zh.zip"),
            Some("translation-en-zh")
        );
        assert_eq!(
            classify_plugin_zip_name("scrshot-plugin-gif-recorder.zip"),
            None
        );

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
        // Legacy Argos layout must no longer be considered an up-to-date catalog install.
        let model_dir = trans_dir.join("models/en-zh/model");
        fs::create_dir_all(&model_dir).unwrap();
        fs::write(model_dir.join("model.bin"), vec![0u8; 1024 * 1024]).unwrap();
        assert!(!is_plugin_installed_in_roots(
            &info,
            std::slice::from_ref(&tmp)
        ));

        let _ = fs::remove_dir_all(&tmp);

        // New bundled local-LLM layout: llama/llama-server.exe + models/*.gguf
        let tmp2 = temp_dir().join(format!("scrshot_trans_plug_llama_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp2);
        let trans2 = tmp2.join("translation");
        fs::create_dir_all(trans2.join("llama")).unwrap();
        fs::create_dir_all(trans2.join("models")).unwrap();
        fs::create_dir_all(trans2.join("_internal")).unwrap();
        fs::create_dir_all(trans2.join("models/en-zh")).unwrap();
        fs::write(trans2.join("translator-engine.exe"), b"legacy").unwrap();
        fs::write(trans2.join("_internal/legacy.dll"), b"legacy").unwrap();
        fs::write(trans2.join("llama/llama-server.exe"), b"stub").unwrap();
        assert!(!is_plugin_installed_in_roots(
            &info,
            std::slice::from_ref(&tmp2)
        ));
        fs::write(trans2.join("models/qwen-test.gguf"), vec![0u8; 1024 * 1024]).unwrap();
        assert!(is_plugin_installed_in_roots(
            &info,
            std::slice::from_ref(&tmp2)
        ));
        // Installing over legacy layout cleans up obsolete CTranslate2 files.
        cleanup_legacy_plugin_files("translation-en-zh", &trans2);
        assert!(!trans2.join("_internal").exists() && !trans2.join("models/en-zh").exists());
        assert!(!trans2.join("translator-engine.exe").exists());
        assert!(trans2.join("llama/llama-server.exe").is_file());
        assert!(trans2.join("models/qwen-test.gguf").is_file());
        let _ = fs::remove_dir_all(&tmp2);
    }

    #[test]
    fn test_extract_rollback_on_bad_second_entry_and_symlink_block() {
        let tmp = temp_dir().join(format!("scrshot_rollback_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        // Archive with a valid first file and a traversal entry second.
        let zp = tmp.join("mixed.zip");
        let f = File::create(&zp).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("new_payload.txt", opts).unwrap();
        std::io::Write::write_all(&mut zw, b"hello").unwrap();
        // ZipWriter normalizes names via enclosed_name check; simulate traversal raw name via raw_name guard.
        zw.start_file("../escape.txt", opts).unwrap();
        std::io::Write::write_all(&mut zw, b"bad").unwrap();
        zw.finish().unwrap();

        let dest = tmp.join("dest");
        fs::create_dir_all(&dest).unwrap();
        assert!(!dest.join("new_payload.txt").exists());
        let r = extract_zip_archive(&zp, &dest);
        assert!(r.is_err(), "traversal archive must fail: {r:?}");
        assert!(
            !dest.join("new_payload.txt").exists(),
            "partial file must be rolled back"
        );
        assert!(!tmp.join("escape.txt").exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_plugin_sha256_verification_and_rollback() {
        let tmp = temp_dir().join(format!("scrshot_plug_sha_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let zip_file = tmp.join("good.zip");
        fs::write(&zip_file, b"abc").unwrap();
        let good_sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_plugin_checksum(&zip_file, good_sha).is_ok());
        assert!(zip_file.exists());

        assert!(verify_plugin_checksum(&zip_file, "deadbeef").is_err());
        assert!(
            !zip_file.exists(),
            "mismatched plugin archive must be deleted"
        );

        assert!(verify_plugin_checksum(&zip_file, "not-a-sha").is_err());
        let _ = fs::remove_dir_all(&tmp);
    }
}
