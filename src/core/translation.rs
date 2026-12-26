use regex::Regex;
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::config::AppConfig;
use super::formula::{find_file_recursive, percent_encode, read_http_string_capped, run_command_with_timeout};
use super::paths::{plugin_search_roots, temp_dir, TempFileGuard};
use super::proxy::build_ureq_agent;

#[derive(Debug, Clone, Default)]
pub struct TranslationResult {
    pub success: bool,
    pub translated_text: String,
    pub engine_name: String,
    pub error_message: String,
    pub elapsed_ms: u64,
}

pub fn language_pairs() -> &'static [(&'static str, &'static str, &'static str)] {
    &[
        ("auto", "zh", "自动检测 → 中文"),
        ("auto", "en", "自动检测 → 英语"),
        ("zh", "en", "中文 → 英语"),
        ("en", "zh", "英语 → 中文"),
        ("zh", "ja", "中文 → 日语"),
        ("ja", "zh", "日语 → 中文"),
        ("zh", "ko", "中文 → 韩语"),
        ("ko", "zh", "韩语 → 中文"),
        ("zh", "ru", "中文 → 俄语"),
        ("ru", "zh", "俄语 → 中文"),
        ("zh", "fr", "中文 → 法语"),
        ("fr", "zh", "法语 → 中文"),
        ("zh", "de", "中文 → 德语"),
        ("de", "zh", "德语 → 中文"),
    ]
}

const MIN_TRANSLATION_MODEL_BYTES: u64 = 1024 * 1024;

fn dir_has_model_weight(dir: &Path, depth: usize) -> bool {
    if depth > 4 {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if dir_has_model_weight(&path, depth + 1) {
                return true;
            }
        } else if meta.is_file() && meta.len() >= MIN_TRANSLATION_MODEL_BYTES {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "bin" | "onnx" | "gguf") {
                return true;
            }
        }
    }
    false
}

pub(crate) fn has_valid_translation_models(exe: &Path) -> bool {
    if !exe.is_file() {
        return false;
    }
    let mut dirs = Vec::new();
    if let Some(dir) = exe.parent() {
        dirs.push(dir.join("models"));
        if let Some(up) = dir.parent() {
            dirs.push(up.join("models"));
        }
    }
    dirs.into_iter()
        .any(|m| m.is_dir() && dir_has_model_weight(&m, 0))
}

fn find_translation_exe() -> Option<PathBuf> {
    let targets = [
        "translator-engine.exe",
        "offline-translator.exe",
        "ctranslate2-runner.exe",
        "marian-cli.exe",
    ];
    let mut fallback: Option<PathBuf> = None;
    for root in plugin_search_roots() {
        for sub in ["translation", "scrshot-plugin-translation-en-zh"] {
            let d = root.join(sub);
            for t in targets {
                let c = d.join(t);
                if c.is_file() {
                    if has_valid_translation_models(&c) {
                        return Some(c);
                    }
                    if fallback.is_none() {
                        fallback = Some(c);
                    }
                }
            }
        }
        if let Some(found) = find_file_recursive(&root, &targets) {
            if has_valid_translation_models(&found) {
                return Some(found);
            }
            if fallback.is_none() {
                fallback = Some(found);
            }
        }
    }
    fallback
}

fn find_models_dir(exe_opt: Option<&Path>) -> Option<PathBuf> {
    if let Some(exe) = exe_opt {
        if let Some(dir) = exe.parent() {
            let m = dir.join("models");
            if m.is_dir() {
                return Some(m);
            }
            if let Some(up) = dir.parent() {
                let m2 = up.join("models");
                if m2.is_dir() {
                    return Some(m2);
                }
            }
        }
    }
    for root in plugin_search_roots() {
        for sub in ["translation/models", "scrshot-plugin-translation-en-zh/models"] {
            let c = root.join(sub);
            if c.is_dir() {
                return Some(c);
            }
        }
    }
    None
}

fn check_local_ollama_model() -> Option<String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(600))
        .build();
    let resp = agent.get("http://127.0.0.1:11434/api/tags").call().ok()?;
    let text = read_http_string_capped(resp, 1024 * 1024).ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    let models = val.get("models")?.as_array()?;
    let first = models.first()?.get("name")?.as_str()?.to_string();
    for item in models {
        if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
            let low = name.to_ascii_lowercase();
            if low.contains("qwen") || low.contains("deepseek") || low.contains("translate") {
                return Some(name.to_string());
            }
        }
    }
    Some(first)
}

pub fn is_offline_translation_exe_ready() -> bool {
    find_translation_exe().is_some_and(|p| has_valid_translation_models(&p))
}

pub fn is_offline_translation_ready() -> bool {
    is_offline_translation_exe_ready() || check_local_ollama_model().is_some()
}

fn ollama_lang_name(code: &str, is_target: bool) -> &'static str {
    match code {
        "zh" if is_target => "Simplified Chinese",
        "zh" => "Chinese",
        "en" => "English",
        "ja" => "Japanese",
        "ko" => "Korean",
        "ru" => "Russian",
        "fr" => "French",
        "de" => "German",
        _ if is_target => "target language",
        _ => "source language",
    }
}

pub fn translate_offline(text: &str, src: &str, tgt: &str) -> TranslationResult {
    let start = Instant::now();
    if text.trim().is_empty() {
        return TranslationResult {
            success: true,
            engine_name: "本地离线神经网络".into(),
            ..Default::default()
        };
    }

    if let Some(model) = check_local_ollama_model() {
        let lang_from = ollama_lang_name(src, false);
        let lang_to = ollama_lang_name(tgt, true);
        let prompt = format!(
            "You are an expert translation engine. Translate the following text from {lang_from} to {lang_to}. Keep the original paragraph layout. Output ONLY the raw translated text with NO conversational filler, NO quotes, NO explanation:\n\n{text}"
        );
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(30))
            .build();
        let payload = json!({
            "model": model,
            "prompt": prompt,
            "stream": false
        });
        if let Ok(resp) = agent
            .post("http://127.0.0.1:11434/api/generate")
            .set("Content-Type", "application/json")
            .send_string(&payload.to_string())
        {
            if let Ok(body) = read_http_string_capped(resp, 4 * 1024 * 1024) {
                if let Ok(val) = serde_json::from_str::<Value>(&body) {
                    if let Some(tr) = val.get("response").and_then(|v| v.as_str()).map(str::trim) {
                        if !tr.is_empty() {
                            return TranslationResult {
                                success: true,
                                translated_text: tr.to_string(),
                                engine_name: format!("本地大模型 ({model})"),
                                error_message: String::new(),
                                elapsed_ms: start.elapsed().as_millis() as u64,
                            };
                        }
                    }
                }
            }
        }
    }

    let Some(exe) = find_translation_exe() else {
        return TranslationResult {
            success: false,
            engine_name: "本地离线神经网络".into(),
            error_message: "未检测到本地离线大模型或独立插件。\n请启动本地大模型服务 (如 Ollama) 或在设置 → 插件中心安装离线翻译包。".into(),
            elapsed_ms: start.elapsed().as_millis() as u64,
            ..Default::default()
        };
    };
    if !has_valid_translation_models(&exe) {
        return TranslationResult {
            success: false,
            engine_name: "本地离线神经网络".into(),
            error_message: "检测到旧版离线翻译占位组件（缺少真实神经网络模型权重）。\n请前往「设置 → 插件中心」下载安装新版离线中英翻译包，或切换「在线通道」使用。".into(),
            elapsed_ms: start.elapsed().as_millis() as u64,
            ..Default::default()
        };
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id();
    let in_file = temp_dir().join(format!("scrshot_trans_in_{pid}_{stamp}.txt"));
    let out_file = temp_dir().join(format!("scrshot_trans_out_{pid}_{stamp}.txt"));
    let _in_guard = TempFileGuard::from_path(in_file.clone());
    let _out_guard = TempFileGuard::from_path(out_file.clone());
    if fs::write(&in_file, text.as_bytes()).is_err() {
        return TranslationResult {
            success: false,
            engine_name: "本地离线神经网络".into(),
            error_message: "无法创建临时待翻译文本文件".into(),
            elapsed_ms: start.elapsed().as_millis() as u64,
            ..Default::default()
        };
    }

    let mut cmd = Command::new(&exe);
    cmd.args(["--from", src, "--to", tgt, "--input"])
        .arg(&in_file)
        .arg("--output")
        .arg(&out_file);
    if let Some(m) = find_models_dir(Some(&exe)) {
        cmd.arg("--models").arg(m);
    }
    if let Some(p) = exe.parent() {
        cmd.current_dir(p);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let output = match run_command_with_timeout(&mut cmd, Duration::from_secs(30), 4 * 1024 * 1024, 1024 * 1024) {
        Ok(o) => o,
        Err((true, _)) => {
            return TranslationResult {
                success: false,
                engine_name: "本地离线神经网络".into(),
                error_message: "离线翻译处理超时 (30秒)".into(),
                elapsed_ms: start.elapsed().as_millis() as u64,
                ..Default::default()
            };
        }
        Err((false, e)) => {
            return TranslationResult {
                success: false,
                engine_name: "本地离线神经网络".into(),
                error_message: format!("启动离线翻译引擎进程失败: {e}"),
                elapsed_ms: start.elapsed().as_millis() as u64,
                ..Default::default()
            };
        }
    };

    if !output.success {
        let err_out = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return TranslationResult {
            success: false,
            engine_name: "本地离线神经网络".into(),
            error_message: if err_out.is_empty() {
                "离线翻译引擎异常退出".into()
            } else {
                err_out
            },
            elapsed_ms: start.elapsed().as_millis() as u64,
            ..Default::default()
        };
    }

    let mut file_buf = Vec::new();
    if let Ok(f) = fs::File::open(&out_file) {
        let _ = f.take(4 * 1024 * 1024).read_to_end(&mut file_buf);
    }
    let mut translated = String::from_utf8_lossy(&file_buf).trim().to_string();
    if translated.is_empty() {
        let std_out = String::from_utf8_lossy(&output.stdout);
        let trimmed = std_out.trim();
        translated = match serde_json::from_str::<Value>(trimmed) {
            Ok(v) => v
                .get("result")
                .and_then(|r| r.as_str())
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
            Err(_) => trimmed.to_string(),
        };
    }

    if translated.is_empty() {
        let err_out = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return TranslationResult {
            success: false,
            engine_name: "本地离线神经网络".into(),
            error_message: if err_out.is_empty() {
                "离线翻译进程未返回有效译文".into()
            } else {
                err_out
            },
            elapsed_ms: start.elapsed().as_millis() as u64,
            ..Default::default()
        };
    }

    TranslationResult {
        success: true,
        translated_text: translated,
        engine_name: "本地离线神经网络 (CTranslate2·100%隐私)".into(),
        error_message: String::new(),
        elapsed_ms: start.elapsed().as_millis() as u64,
    }
}

fn youdao_type(src: &str, tgt: &str) -> &'static str {
    match (src, tgt) {
        ("zh", "en") => "ZH_CN2EN",
        ("en", "zh") => "EN2ZH_CN",
        ("zh", "ja") => "ZH_CN2JA",
        ("ja", "zh") => "JA2ZH_CN",
        ("zh", "ko") => "ZH_CN2KR",
        ("ko", "zh") => "KR2ZH_CN",
        ("zh", "ru") => "ZH_CN2RU",
        ("ru", "zh") => "RU2ZH_CN",
        ("zh", "fr") => "ZH_CN2FR",
        ("fr", "zh") => "FR2ZH_CN",
        ("zh", "de") => "ZH_CN2DE",
        ("de", "zh") => "DE2ZH_CN",
        _ => "AUTO",
    }
}

fn map_google_lang(lang: &str) -> &str {
    if lang.is_empty() || lang == "auto" {
        "auto"
    } else if lang.starts_with("zh") {
        "zh-CN"
    } else if lang.starts_with("en") {
        "en"
    } else if lang.starts_with("ja") {
        "ja"
    } else if lang.starts_with("ko") {
        "ko"
    } else if lang.starts_with("ru") {
        "ru"
    } else if lang.starts_with("fr") {
        "fr"
    } else if lang.starts_with("de") {
        "de"
    } else {
        lang
    }
}

pub fn translate_online(text: &str, src: &str, tgt: &str, cfg: &AppConfig) -> TranslationResult {
    let start = Instant::now();
    if text.trim().is_empty() {
        return TranslationResult {
            success: true,
            engine_name: "在线直连 (国内高速通道)".into(),
            ..Default::default()
        };
    }

    // 1. Primary: Youdao mobile translate (no key, fast in CN)
    let agent = build_ureq_agent(cfg, 6);
    let body = format!(
        "inputtext={}&type={}",
        percent_encode(text),
        percent_encode(youdao_type(src, tgt))
    );
    if let Ok(resp) = agent
        .post("https://m.youdao.com/translate")
        .set("Content-Type", "application/x-www-form-urlencoded")
        .set("User-Agent", "Mozilla/5.0 (iPhone; CPU iPhone OS 16_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148")
        .set("Referer", "https://m.youdao.com/translate")
        .set("Origin", "https://m.youdao.com")
        .send_string(&body)
    {
        if let Ok(html) = read_http_string_capped(resp, 2 * 1024 * 1024) {
            if let Some(parsed) = parse_youdao_html(&html) {
                return TranslationResult {
                    success: true,
                    translated_text: parsed,
                    engine_name: "在线直连 (国内高速通道)".into(),
                    error_message: String::new(),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                };
            }
        }
    }

    // 2. Fallback: Google GTX via POST form to avoid HTTP 414 on long OCR text
    let gtx_agent = build_ureq_agent(cfg, 4);
    let gtx_body = format!(
        "client=gtx&sl={}&tl={}&dt=t&q={}",
        percent_encode(map_google_lang(src)),
        percent_encode(map_google_lang(tgt)),
        percent_encode(text)
    );
    if let Ok(resp) = gtx_agent
        .post("https://translate.googleapis.com/translate_a/single")
        .set("Content-Type", "application/x-www-form-urlencoded")
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        .send_string(&gtx_body)
    {
        if let Ok(data) = read_http_string_capped(resp, 2 * 1024 * 1024) {
            if let Ok(Value::Array(root)) = serde_json::from_str::<Value>(&data) {
                if let Some(Value::Array(items)) = root.first() {
                    let mut tr = String::new();
                    for item in items {
                        if let Some(seg) = item.as_array().and_then(|a| a.first()).and_then(|v| v.as_str()) {
                            tr.push_str(seg);
                        }
                    }
                    if !tr.is_empty() {
                        return TranslationResult {
                            success: true,
                            translated_text: tr,
                            engine_name: "在线直连 (高速通道)".into(),
                            error_message: String::new(),
                            elapsed_ms: start.elapsed().as_millis() as u64,
                        };
                    }
                }
            }
        }
    }

    TranslationResult {
        success: false,
        engine_name: "在线直连 (国内高速通道)".into(),
        error_message: "在线网络请求超时，请检查网络连接或切换为纯本地离线模型。".into(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        ..Default::default()
    }
}

fn parse_youdao_html(html: &str) -> Option<String> {
    static UL_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static LI_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static TAG_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let ul_re = UL_RE
        .get_or_init(|| Regex::new(r#"(?s)<ul\s+id="translateResult">(.*?)</ul>"#).ok())
        .as_ref()?;
    let li_re = LI_RE
        .get_or_init(|| Regex::new(r"(?s)<li>(.*?)</li>").ok())
        .as_ref()?;
    let tag_re = TAG_RE
        .get_or_init(|| Regex::new(r"<[^>]*>").ok())
        .as_ref()?;

    let ul = ul_re.captures(html)?.get(1)?.as_str();
    let mut lines = Vec::new();
    for cap in li_re.captures_iter(ul) {
        let Some(inner) = cap.get(1) else { continue };
        let stripped = tag_re.replace_all(inner.as_str(), "");
        // Decode &amp; last to avoid double-unescaping sequences like &amp;lt;div&amp;gt;
        let unesc = stripped
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&#39;", "'")
            .replace("&nbsp;", " ")
            .replace("&amp;", "&");
        let t = unesc.trim();
        if !t.is_empty() {
            lines.push(t.to_string());
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_youdao_and_lang_map() {
        let html = r##"<div><ul id="translateResult"><li>你好 &amp; 世界 &amp;lt;div&amp;gt;</li><li><a href="#">测试</a></li></ul></div>"##;
        assert_eq!(parse_youdao_html(html).as_deref(), Some("你好 & 世界 &lt;div&gt;\n测试"));
        assert_eq!(ollama_lang_name("ko", true), "Korean");
        assert_eq!(ollama_lang_name("ru", true), "Russian");
        assert_eq!(ollama_lang_name("fr", true), "French");
        assert_eq!(ollama_lang_name("de", true), "German");
    }

    #[test]
    fn test_has_valid_translation_models() {
        let tmp = temp_dir().join(format!("scrshot_trans_models_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let exe = tmp.join("translator-engine.exe");
        fs::write(&exe, b"stub").unwrap();
        assert!(!has_valid_translation_models(&exe));

        let model_dir = tmp.join("models/en-zh/model");
        fs::create_dir_all(&model_dir).unwrap();
        let model_bin = model_dir.join("model.bin");
        fs::write(&model_bin, b"tiny-fake").unwrap();
        assert!(!has_valid_translation_models(&exe));

        let real_size = vec![0u8; MIN_TRANSLATION_MODEL_BYTES as usize];
        fs::write(&model_bin, real_size).unwrap();
        assert!(has_valid_translation_models(&exe));

        let _ = fs::remove_dir_all(&tmp);
    }
}
