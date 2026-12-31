//! Lightweight online-first translation with persistent + incremental line caching.
//!
//! Design (inspired by QQ's local translation scheduler, without bundling heavy local LLMs):
//! - Online primary: Google neural translation (fast keep-alive HTTPS agent pool), Youdao domestic fallback.
//! - Persistent cache on disk (`cache/trans_cache.json`) + in-memory mirror for instant repeat hits.
//! - Line-level incremental caching: unchanged lines hit cache immediately; only changed lines hit network.
//! - Script-based source detection per line so mixed CN/EN text isn't forced into the wrong direction;
//!   lines already in the target language are skipped.
//! - Optional local Ollama support for users who run Ollama themselves (no bundled offline model/plugin).

use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::config::AppConfig;
use super::formula::{percent_encode, read_http_string_capped};
use super::proxy::build_ureq_agent;
use super::trans_cache;

#[derive(Debug, Clone, Default)]
pub struct TranslationResult {
    pub success: bool,
    pub translated_text: String,
    pub engine_name: String,
    pub error_message: String,
    pub elapsed_ms: u64,
    /// Source was already in the target language (nothing needed translating).
    pub already_target: bool,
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

fn normalize_lang(code: &str) -> &'static str {
    let c = code.trim().to_ascii_lowercase();
    if c.starts_with("zh") {
        "zh"
    } else if c.starts_with("en") {
        "en"
    } else if c.starts_with("ja") {
        "ja"
    } else if c.starts_with("ko") {
        "ko"
    } else if c.starts_with("ru") {
        "ru"
    } else if c.starts_with("fr") {
        "fr"
    } else if c.starts_with("de") {
        "de"
    } else {
        "auto"
    }
}

fn lang_display_name(code: &str) -> &'static str {
    match normalize_lang(code) {
        "zh" => "中文",
        "en" => "英语",
        "ja" => "日语",
        "ko" => "韩语",
        "ru" => "俄语",
        "fr" => "法语",
        "de" => "德语",
        _ => "目标语言",
    }
}

fn lang_english_name(code: &str) -> &'static str {
    match normalize_lang(code) {
        "zh" => "Simplified Chinese",
        "en" => "English",
        "ja" => "Japanese",
        "ko" => "Korean",
        "ru" => "Russian",
        "fr" => "French",
        "de" => "German",
        _ => "English",
    }
}

fn map_google_lang(code: &str) -> &'static str {
    match normalize_lang(code) {
        "zh" => "zh-CN",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        "ru" => "ru",
        "fr" => "fr",
        "de" => "de",
        _ => "auto",
    }
}

fn youdao_type(src: &str, tgt: &str) -> String {
    let s = normalize_lang(src);
    let t = normalize_lang(tgt);
    match (s, t) {
        ("zh", "en") => "ZH_CN2EN".to_string(),
        ("en", "zh") => "EN2ZH_CN".to_string(),
        ("zh", "ja") => "ZH_CN2JA".to_string(),
        ("ja", "zh") => "JA2ZH_CN".to_string(),
        ("zh", "ko") => "ZH_CN2KR".to_string(),
        ("ko", "zh") => "KR2ZH_CN".to_string(),
        ("zh", "fr") => "ZH_CN2FR".to_string(),
        ("fr", "zh") => "FR2ZH_CN".to_string(),
        ("zh", "de") => "ZH_CN2DE".to_string(),
        ("de", "zh") => "DE2ZH_CN".to_string(),
        (_, "zh") => format!("{}2ZH_CN", s.to_ascii_uppercase()),
        ("zh", _) => format!("ZH_CN2{}", t.to_ascii_uppercase()),
        _ => "AUTO".to_string(),
    }
}

/// Script-based source language detection (Chinese/Japanese/Korean/Russian/English).
pub fn detect_source_language(text: &str) -> Option<&'static str> {
    let mut han = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut cyrillic = 0usize;
    let mut latin_words = 0usize;
    for token in text.split_whitespace() {
        let mut has_latin = false;
        for ch in token.chars() {
            if ('\u{4E00}'..='\u{9FFF}').contains(&ch) || ('\u{3400}'..='\u{4DBF}').contains(&ch) {
                han += 1;
            } else if ('\u{3040}'..='\u{30FF}').contains(&ch) {
                kana += 1;
            } else if ('\u{AC00}'..='\u{D7AF}').contains(&ch)
                || ('\u{1100}'..='\u{11FF}').contains(&ch)
            {
                hangul += 1;
            } else if ('\u{0400}'..='\u{04FF}').contains(&ch) {
                cyrillic += 1;
            } else if ch.is_ascii_alphabetic() {
                has_latin = true;
            }
        }
        if has_latin {
            latin_words += 1;
        }
    }
    if kana >= 2 {
        return Some("ja");
    }
    if hangul >= 2 {
        return Some("ko");
    }
    if cyrillic >= 4 && cyrillic >= latin_words * 3 {
        return Some("ru");
    }
    if han >= 2 && han as f32 >= latin_words as f32 * 1.2 {
        return Some("zh");
    }
    if latin_words >= 2 && (han == 0 || latin_words >= han * 3) {
        return Some("en");
    }
    None
}

fn ok_result(
    translated_text: String,
    engine_name: String,
    start: Instant,
    already_target: bool,
) -> TranslationResult {
    TranslationResult {
        success: true,
        translated_text,
        engine_name,
        error_message: String::new(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        already_target,
    }
}

fn err_result(msg: impl Into<String>, start: Instant) -> TranslationResult {
    TranslationResult {
        success: false,
        translated_text: String::new(),
        engine_name: "翻译失败".into(),
        error_message: msg.into(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        already_target: false,
    }
}

// ---------------------------------------------------------------------------
// Keep-alive HTTP agent pool (reuses TLS connections across translation calls)
// ---------------------------------------------------------------------------

static ONLINE_AGENT_POOL: OnceLock<Mutex<HashMap<String, ureq::Agent>>> = OnceLock::new();

fn pooled_online_agent(cfg: &AppConfig, timeout_secs: u64) -> ureq::Agent {
    let pool = ONLINE_AGENT_POOL.get_or_init(|| Mutex::new(HashMap::new()));
    let key = format!(
        "{}:{}:{}:{}:{}",
        timeout_secs,
        cfg.proxy_type as i32,
        cfg.proxy_protocol as i32,
        cfg.proxy_host,
        cfg.proxy_port
    );
    let mut map = pool.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(agent) = map.get(&key) {
        return agent.clone();
    }
    let agent = build_ureq_agent(cfg, timeout_secs);
    if map.len() < 16 {
        map.insert(key, agent.clone());
    }
    agent
}

// ---------------------------------------------------------------------------
// Online backends: Google GTX primary, Youdao domestic fallback
// ---------------------------------------------------------------------------

fn parse_google_gtx(body: &str) -> Option<String> {
    let val: Value = serde_json::from_str(body).ok()?;
    let outer = val.get(0)?.as_array()?;
    let mut out = String::new();
    for seg in outer {
        if let Some(s) = seg.get(0).and_then(|v| v.as_str()) {
            out.push_str(s);
        }
    }
    let trimmed = out.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn google_request_once(
    agent: &ureq::Agent,
    text: &str,
    src: &str,
    tgt: &str,
) -> Result<String, (bool, String)> {
    let body = format!(
        "client=gtx&sl={}&tl={}&dt=t&q={}",
        percent_encode(map_google_lang(src)),
        percent_encode(map_google_lang(tgt)),
        percent_encode(text)
    );
    let resp = agent
        .post("https://translate.googleapis.com/translate_a/single")
        .set("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8")
        .set(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36",
        )
        .send_string(&body)
        .map_err(|e| match &e {
            ureq::Error::Status(code, _) => (*code == 429 || (500..600).contains(code), format!("HTTP {code}")),
            ureq::Error::Transport(t) => (true, format!("网络错误: {t}")),
        })?;
    let raw = resp
        .into_string()
        .map_err(|e| (true, format!("读取响应失败: {e}")))?;
    parse_google_gtx(&raw).ok_or((false, "Google 返回格式异常".to_string()))
}

fn google_block(text: &str, src: &str, tgt: &str, cfg: &AppConfig) -> Result<String, String> {
    let agent = pooled_online_agent(cfg, 10);
    for attempt in 0..2 {
        match google_request_once(&agent, text, src, tgt) {
            Ok(s) => return Ok(s),
            Err((retryable, msg)) => {
                if !retryable || attempt == 1 {
                    return Err(format!("Google 翻译失败: {msg}"));
                }
                // Backoff on rate-limit / transient errors (mirrors QQ's 204/429 delayed retry).
                std::thread::sleep(Duration::from_millis(350 * (attempt as u64 + 1)));
            }
        }
    }
    Err("Google 翻译失败".into())
}

fn parse_youdao_html(html: &str) -> Option<String> {
    static UL_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static LI_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static TAG_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let ul_re = UL_RE
        .get_or_init(|| Regex::new(r#"(?s)<ul[^>]*id="translateResult"[^>]*>(.*?)</ul>"#).ok())
        .as_ref()?;
    let li_re = LI_RE
        .get_or_init(|| Regex::new(r#"(?s)<li[^>]*>(.*?)</li>"#).ok())
        .as_ref()?;
    let tag_re = TAG_RE
        .get_or_init(|| Regex::new(r"<[^>]+>").ok())
        .as_ref()?;
    let cap = ul_re.captures(html)?;
    let inner = cap.get(1)?.as_str();
    let mut lines = Vec::new();
    for li in li_re.captures_iter(inner) {
        if let Some(c) = li.get(1) {
            let stripped = tag_re.replace_all(c.as_str(), "");
            let decoded = stripped
                .replace("<br/>", "\n")
                .replace("<br>", "\n")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&amp;", "&")
                .trim()
                .to_string();
            if !decoded.is_empty() {
                lines.push(decoded);
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn youdao_block(text: &str, src: &str, tgt: &str, cfg: &AppConfig) -> Result<String, String> {
    let agent = pooled_online_agent(cfg, 6);
    let body = format!(
        "inputtext={}&type={}",
        percent_encode(text),
        percent_encode(&youdao_type(src, tgt))
    );
    let resp = agent
        .post("https://m.youdao.com/translate")
        .set("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8")
        .set("User-Agent", "Mozilla/5.0 (iPhone; CPU iPhone OS 16_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148")
        .set("Referer", "https://m.youdao.com/translate")
        .set("Origin", "https://m.youdao.com")
        .send_string(&body)
        .map_err(|e| format!("有道请求失败: {e}"))?;
    let html = read_http_string_capped(resp, 2 * 1024 * 1024)
        .map_err(|e| format!("读取有道响应失败: {e}"))?;
    parse_youdao_html(&html).ok_or_else(|| "有道返回空译文".to_string())
}

fn online_block(
    text: &str,
    src: &str,
    tgt: &str,
    cfg: &AppConfig,
) -> Result<(String, String), String> {
    match google_block(text, src, tgt, cfg) {
        Ok(s) => Ok((s, "Google 神经网络".into())),
        Err(g_err) => match youdao_block(text, src, tgt, cfg) {
            Ok(s) => Ok((s, "有道国内直连".into())),
            Err(y_err) => Err(format!(
                "在线翻译暂不可用 ({g_err}；{y_err})，请检查网络或代理设置"
            )),
        },
    }
}

// ---------------------------------------------------------------------------
// Optional local Ollama (only when user runs Ollama themselves)
// ---------------------------------------------------------------------------

fn ollama_http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .timeout_connect(Duration::from_millis(600))
        .timeout_read(Duration::from_secs(90))
        .timeout_write(Duration::from_secs(10))
        .build()
}

fn query_ollama_models() -> Vec<String> {
    let agent = ollama_http_agent();
    let Ok(resp) = agent.get("http://127.0.0.1:11434/api/tags").call() else {
        return Vec::new();
    };
    let Ok(raw) = read_http_string_capped(resp, 1024 * 1024) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    val.get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn pick_ollama_model(models: &[String]) -> Option<String> {
    for prefer in ["qwen", "deepseek", "gemma", "translate", "llama"] {
        if let Some(m) = models.iter().find(|m| m.to_lowercase().contains(prefer)) {
            return Some(m.clone());
        }
    }
    models.first().cloned()
}

fn cached_ollama_model() -> Option<String> {
    static CACHE: OnceLock<Mutex<(Instant, Option<String>)>> = OnceLock::new();
    let slot = CACHE.get_or_init(|| Mutex::new((Instant::now() - Duration::from_secs(60), None)));
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    if guard.0.elapsed() < Duration::from_secs(20) {
        return guard.1.clone();
    }
    let model = pick_ollama_model(&query_ollama_models());
    guard.0 = Instant::now();
    guard.1 = model.clone();
    model
}

fn ollama_block(text: &str, src: &str, tgt: &str, model: &str) -> Result<(String, String), String> {
    let prompt = format!(
        "Translate the following text from {} to {}. Preserve line breaks and code/path formatting. Output ONLY the raw translation with no quotes or explanations:\n\n{}",
        lang_english_name(src),
        lang_english_name(tgt),
        text
    );
    let body = json!({ "model": model, "prompt": prompt, "stream": false }).to_string();
    let agent = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .timeout(Duration::from_secs(90))
        .build();
    let resp = agent
        .post("http://127.0.0.1:11434/api/generate")
        .set("Content-Type", "application/json")
        .send_string(&body)
        .map_err(|e| format!("本地 Ollama 请求失败: {e}"))?;
    let raw = read_http_string_capped(resp, 4 * 1024 * 1024)
        .map_err(|e| format!("读取 Ollama 响应失败: {e}"))?;
    let val: Value = serde_json::from_str(&raw).map_err(|e| format!("Ollama 响应格式错误: {e}"))?;
    let out = val
        .get("response")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if out.is_empty() {
        Err("本地 Ollama 返回空译文".into())
    } else {
        Ok((out, format!("本地 Ollama ({model})")))
    }
}

// ---------------------------------------------------------------------------
// Public entry points with persistent + incremental line cache
// ---------------------------------------------------------------------------

pub fn is_offline_translation_exe_ready() -> bool {
    // Bundled offline translation models are retired; local mode now only uses user-run Ollama.
    false
}

pub fn is_offline_translation_ready() -> bool {
    cached_ollama_model().is_some()
}

pub fn translate_online(text: &str, src: &str, tgt: &str, cfg: &AppConfig) -> TranslationResult {
    let cfg_clone = cfg.clone();
    translate_incremental(text, src, tgt, &move |block, s, t| {
        online_block(block, s, t, &cfg_clone)
    })
}

pub fn translate_offline(text: &str, src: &str, tgt: &str) -> TranslationResult {
    let cfg = AppConfig::load();
    translate_incremental(text, src, tgt, &move |block, s, t| {
        if let Some(model) = cached_ollama_model() {
            match ollama_block(block, s, t, &model) {
                Ok(r) => return Ok(r),
                Err(_) => {
                    // Fall through to online fallback.
                }
            }
        }
        online_block(block, s, t, &cfg)
    })
}

fn translate_incremental<F>(text: &str, src: &str, tgt: &str, backend: &F) -> TranslationResult
where
    F: Fn(&str, &str, &str) -> Result<(String, String), String>,
{
    let start = Instant::now();
    if text.trim().is_empty() {
        return ok_result(String::new(), "无需翻译".into(), start, false);
    }

    let tgt_norm = normalize_lang(tgt);
    let src_norm = normalize_lang(src);
    let doc_src = if src_norm == "auto" {
        detect_source_language(text).unwrap_or("en")
    } else {
        src_norm
    };

    let normalized_text = text.replace("\r\n", "\n");
    let lines: Vec<String> = normalized_text.split('\n').map(str::to_string).collect();
    let mut slots: Vec<Option<String>> = vec![None; lines.len()];
    let mut needs_translation = 0usize;
    let mut cache_hits = 0usize;

    let mut miss_indices: Vec<usize> = Vec::new();
    let mut line_srcs: Vec<&str> = Vec::with_capacity(lines.len());

    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.chars().any(char::is_alphabetic) {
            slots[i] = Some(line.clone());
            line_srcs.push(tgt_norm);
            continue;
        }
        let ls = if src_norm == "auto" {
            detect_source_language(line).unwrap_or(doc_src)
        } else {
            src_norm
        };
        if ls == tgt_norm {
            slots[i] = Some(line.clone());
            line_srcs.push(ls);
            continue;
        }
        needs_translation += 1;
        line_srcs.push(ls);
        let key = trans_cache::cache_key(ls, tgt_norm, line);
        if let Some(hit) = trans_cache::lookup(&key) {
            slots[i] = Some(hit);
            cache_hits += 1;
        } else {
            miss_indices.push(i);
        }
    }

    let mut last_label = String::from("在线直连");
    let mut fresh_translated = 0usize;

    // Group consecutive cache misses into small batches of the same source language.
    let mut pos = 0usize;
    while pos < miss_indices.len() {
        let batch_src = line_srcs[miss_indices[pos]];
        let mut batch: Vec<usize> = Vec::new();
        let mut batch_chars = 0usize;
        while pos < miss_indices.len() {
            let idx = miss_indices[pos];
            if !batch.is_empty()
                && (batch.len() >= 16
                    || line_srcs[idx] != batch_src
                    || batch_chars + lines[idx].len() > 1_200)
            {
                break;
            }
            batch_chars += lines[idx].len();
            batch.push(idx);
            pos += 1;
        }

        let joined = batch
            .iter()
            .map(|&i| lines[i].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let mut to_store: Vec<(String, String)> = Vec::new();

        let batch_ok = match backend(&joined, batch_src, tgt_norm) {
            Ok((out, label)) => {
                let parts: Vec<String> = out
                    .replace("\r\n", "\n")
                    .split('\n')
                    .map(|p| p.trim().to_string())
                    .collect();
                if parts.len() == batch.len() && parts.iter().all(|p| !p.is_empty()) {
                    last_label = label;
                    fresh_translated += batch.len();
                    for (&idx, val) in batch.iter().zip(parts) {
                        let k = trans_cache::cache_key(batch_src, tgt_norm, &lines[idx]);
                        to_store.push((k, val.clone()));
                        slots[idx] = Some(val);
                    }
                    true
                } else {
                    false
                }
            }
            Err(_) => false,
        };

        if !batch_ok {
            // Line-count mismatch or batch error: translate per-line for guaranteed alignment.
            for &idx in &batch {
                let line = &lines[idx];
                match backend(line, batch_src, tgt_norm) {
                    Ok((out, label)) => {
                        let cleaned = out.trim().to_string();
                        if cleaned.is_empty() {
                            slots[idx] = Some(line.clone());
                        } else {
                            last_label = label;
                            fresh_translated += 1;
                            let k = trans_cache::cache_key(batch_src, tgt_norm, line);
                            to_store.push((k, cleaned.clone()));
                            slots[idx] = Some(cleaned);
                        }
                    }
                    Err(e) => return err_result(e, start),
                }
            }
        }

        trans_cache::store_many(&to_store);
    }

    let final_text = slots
        .into_iter()
        .map(|s| s.unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");

    if needs_translation == 0 {
        return ok_result(
            final_text,
            format!(
                "检测为{}，已是目标语言，无需翻译",
                lang_display_name(tgt_norm)
            ),
            start,
            true,
        );
    }

    let engine_name = if fresh_translated == 0 && cache_hits > 0 {
        "本地持久缓存命中 (0 网络请求)".to_string()
    } else if cache_hits > 0 {
        format!("{last_label} · 增量缓存命中 {cache_hits} 行")
    } else {
        last_label
    };
    ok_result(final_text, engine_name, start, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_source_language() {
        assert_eq!(
            detect_source_language("Hello world, this is a test."),
            Some("en")
        );
        assert_eq!(
            detect_source_language(
                "远端核验：GitHub API 返回的 4 个资产大小一致，状态均为 uploaded"
            ),
            Some("zh")
        );
        assert_eq!(
            detect_source_language("请把 /releases/tag/v2.1.8 写入 README"),
            Some("zh")
        );
        assert_eq!(
            detect_source_language("これは日本語のテストです。"),
            Some("ja")
        );
        assert_eq!(
            detect_source_language("한국어 번역 테스트입니다."),
            Some("ko")
        );
        assert_eq!(detect_source_language("12345 !!!"), None);
    }

    #[test]
    fn test_incremental_cache_line_level_and_target_skip() {
        // Isolated in-memory store test via backend call counting on unique strings.
        // Use global cache with unique nonce suffix so tests never collide.
        let nonce = format!(
            "{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let line_a = format!("Hello world alpha {nonce}");
        let line_b = format!("Hello world beta {nonce}");
        let input1 = format!("{line_a}\n{line_b}\n这是中文行");
        let calls = std::cell::Cell::new(0usize);

        let r1 = translate_incremental(&input1, "auto", "zh", &|block, s, t| {
            calls.set(calls.get() + 1);
            let out = block
                .split('\n')
                .map(|l| format!("译[{s}->{t}]:{l}"))
                .collect::<Vec<_>>()
                .join("\n");
            Ok((out, "MockEngine".into()))
        });
        assert!(r1.success);
        assert_eq!(
            calls.get(),
            1,
            "two English misses should batch into 1 call"
        );
        assert!(r1.translated_text.contains(&format!("译[en->zh]:{line_a}")));
        assert!(
            r1.translated_text.ends_with("这是中文行"),
            "target line skipped"
        );

        // Second run changes ONLY line_b; line_a must come from persistent cache (1 network call for line_b only).
        let line_b2 = format!("Hello world beta edited {nonce}");
        let input2 = format!("{line_a}\n{line_b2}\n这是中文行");
        calls.set(0);
        let r2 = translate_incremental(&input2, "auto", "zh", &|block, _, _| {
            calls.set(calls.get() + 1);
            assert_eq!(
                block,
                line_b2.as_str(),
                "unchanged line_a must not be re-sent to network!"
            );
            Ok((format!("新译:{block}"), "MockEngine".into()))
        });
        assert!(r2.success);
        assert_eq!(calls.get(), 1);
        assert!(r2.translated_text.contains(&format!("译[en->zh]:{line_a}")));
        assert!(r2.translated_text.contains(&format!("新译:{line_b2}")));
        assert!(
            r2.engine_name.contains("增量缓存命中"),
            "label={}",
            r2.engine_name
        );

        // Third run identical to input2 -> 0 network calls (pure persistent cache hit).
        calls.set(0);
        let r3 = translate_incremental(&input2, "auto", "zh", &|_, _, _| {
            calls.set(calls.get() + 1);
            Ok(("SHOULD_NOT_BE_CALLED".into(), "Mock".into()))
        });
        assert!(r3.success);
        assert_eq!(
            calls.get(),
            0,
            "pure cache hit must issue zero network calls"
        );
        assert_eq!(r3.engine_name, "本地持久缓存命中 (0 网络请求)");
        assert_eq!(r3.translated_text, r2.translated_text);

        // Pure target-language input -> already_target flag set, zero network calls.
        let r4 = translate_incremental(
            "远端核验已完成，无需处理。",
            "auto",
            "zh",
            &|_, _, _| panic!("backend must not run when already target"),
        );
        assert!(r4.success && r4.already_target);
    }

    #[test]
    #[ignore = "requires internet access to Google/Youdao"]
    fn test_live_online_google_and_cache_e2e_ignored() {
        // Run manually with `--ignored` when network is available.
        let cfg = AppConfig::default();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let sentence = format!("Remote verification completed successfully at block {stamp}.");
        let r = translate_online(&sentence, "en", "zh", &cfg);
        assert!(r.success, "live online failed: {}", r.error_message);
        assert!(r
            .translated_text
            .chars()
            .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));
        let r2 = translate_online(&sentence, "en", "zh", &cfg);
        assert_eq!(r2.engine_name, "本地持久缓存命中 (0 网络请求)");
        eprintln!(
            "LIVE e2e: first={:?} ({} ms), second_cache={:?} ({} ms)",
            r.translated_text, r.elapsed_ms, r2.translated_text, r2.elapsed_ms
        );
    }
}
