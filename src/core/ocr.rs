use serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::char_edit::{OcrLine, OcrResult, OcrWord};
use super::formula::{find_file_recursive, run_command_with_timeout, TempFileGuard};
use super::image_exporter::save_bgra_image;
use super::paths::{exe_dir, plugins_root_dir, temp_dir};
use super::scroll_stitcher::resize_bgra_bilinear;
use super::smart_snapper::RectI;

pub fn find_rapidocr_exe() -> Option<PathBuf> {
    let app = exe_dir();
    let targets = ["RapidOCR-json.exe", "rapidocr.exe"];
    let candidates = [
        app.join("plugins/ocr/RapidOCR-json.exe"),
        app.join("plugins/ocr/rapidocr.exe"),
        app.join("plugins/scrshot-plugin-rapidocr-engine/RapidOCR-json.exe"),
        app.join("plugins/rapidocr/RapidOCR-json.exe"),
        app.join("rapidocr/RapidOCR-json.exe"),
        PathBuf::from("plugins/ocr/RapidOCR-json.exe"),
        PathBuf::from("rapidocr/RapidOCR-json.exe"),
    ];
    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
    }
    find_file_recursive(&plugins_root_dir(), &targets)
        .or_else(|| find_file_recursive(Path::new("plugins"), &targets))
}

pub fn is_rapidocr_ready() -> bool {
    find_rapidocr_exe().is_some()
}

pub fn recognize_rapidocr(bgra: &[u8], width: u32, height: u32, dpr: f64) -> OcrResult {
    let dpr = if dpr.is_finite() && dpr > 0.0 { dpr } else { 1.0 };
    let mut res = OcrResult {
        dpr,
        ..Default::default()
    };
    if width == 0
        || height == 0
        || (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .is_none_or(|need| bgra.len() < need)
    {
        res.error_message = "待识别图像数据为空或尺寸无效".into();
        return res;
    }
    let Some(exe) = find_rapidocr_exe() else {
        res.error_message = "未检测到 RapidOCR 运行组件。\n请在插件中心安装或将 RapidOCR-json.exe 放入 plugins/ocr/。".into();
        return res;
    };

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_png = temp_dir().join(format!("scrshot_rapidocr_{}_{stamp}.png", std::process::id()));
    let _temp_guard = TempFileGuard(temp_png.clone());
    if let Err(e) = save_bgra_image(bgra, width, height, &temp_png) {
        res.error_message = format!("临时图像写入失败: {e}");
        return res;
    }

    let mut img_arg = OsString::from("--image_path=");
    img_arg.push(&temp_png);
    let mut cmd = Command::new(&exe);
    cmd.arg("--ensureAscii=0")
        .arg("--ensureLogger=0")
        .arg(img_arg);
    if let Some(p) = exe.parent() {
        cmd.current_dir(p);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let out = match run_command_with_timeout(&mut cmd, Duration::from_secs(15), 8 * 1024 * 1024, 1024 * 1024) {
        Ok(o) => o,
        Err((true, _)) => {
            res.error_message = "RapidOCR 识别处理超时".into();
            return res;
        }
        Err((false, e)) => {
            res.error_message = format!("启动 RapidOCR 推理进程失败: {e}");
            return res;
        }
    };

    let stdout_str = String::from_utf8_lossy(&out.stdout);
    let json_slice = if let (Some(s), Some(e)) = (stdout_str.find('{'), stdout_str.rfind('}')) {
        if e >= s {
            &stdout_str[s..=e]
        } else {
            stdout_str.as_ref()
        }
    } else {
        stdout_str.as_ref()
    };

    let Ok(root) = serde_json::from_str::<Value>(json_slice) else {
        let raw = stdout_str.trim();
        if !raw.is_empty() {
            res.success = true;
            res.full_text = raw.to_string();
            let lb = RectI::new(0, 0, (width as f64 / dpr).round() as i32, (height as f64 / dpr).round() as i32);
            res.lines.push(OcrLine {
                text: raw.to_string(),
                confidence: 1.0,
                bounding_box: RectI::new(0, 0, width as i32, height as i32),
                logical_box: lb,
                words: vec![],
            });
            return res;
        }
        res.error_message = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if res.error_message.is_empty() {
            res.error_message = "RapidOCR 未返回识别数据".into();
        }
        return res;
    };

    let code = root.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
    if code == 101 {
        res.success = true;
        return res;
    }
    if code != 100 && root.get("code").is_some() {
        res.error_message = root
            .get("msg")
            .and_then(|v| v.as_str())
            .unwrap_or("RapidOCR 推理异常")
            .to_string();
        return res;
    }

    res.success = true;
    let mut full_lines = Vec::new();
    if let Some(arr) = root.get("data").and_then(|v| v.as_array()) {
        for block in arr {
            let text = block.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
            if text.is_empty() {
                continue;
            }
            let score = block.get("score").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
            let mut min_x = i32::MAX;
            let mut min_y = i32::MAX;
            let mut max_x = i32::MIN;
            let mut max_y = i32::MIN;
            if let Some(box_arr) = block.get("box").and_then(|v| v.as_array()) {
                for pt in box_arr {
                    if let Some(coords) = pt.as_array() {
                        if coords.len() >= 2 {
                            let raw_x = coords[0].as_f64().unwrap_or(0.0);
                            let raw_y = coords[1].as_f64().unwrap_or(0.0);
                            if !raw_x.is_finite() || !raw_y.is_finite() {
                                continue;
                            }
                            let px = raw_x.clamp(-100_000.0, 100_000.0).round() as i32;
                            let py = raw_y.clamp(-100_000.0, 100_000.0).round() as i32;
                            min_x = min_x.min(px);
                            min_y = min_y.min(py);
                            max_x = max_x.max(px);
                            max_y = max_y.max(py);
                        }
                    }
                }
            }
            let phys = if min_x <= max_x && min_y <= max_y {
                RectI::new(
                    min_x,
                    min_y,
                    max_x.saturating_sub(min_x),
                    max_y.saturating_sub(min_y),
                )
            } else {
                RectI::new(0, 0, width.min(i32::MAX as u32) as i32, height.min(i32::MAX as u32) as i32)
            };
            let log = RectI::new(
                (phys.x as f64 / dpr).round() as i32,
                (phys.y as f64 / dpr).round() as i32,
                (phys.w as f64 / dpr).round() as i32,
                (phys.h as f64 / dpr).round() as i32,
            );
            res.lines.push(OcrLine {
                text: text.to_string(),
                confidence: score,
                bounding_box: phys,
                logical_box: log,
                words: vec![OcrWord {
                    text: text.to_string(),
                    confidence: score,
                    bounding_box: phys,
                    logical_box: log,
                }],
            });
            full_lines.push(text.to_string());
        }
    }
    res.full_text = full_lines.join("\n");
    res
}

#[cfg(windows)]
pub fn recognize_windows_media_ocr(bgra: &[u8], width: u32, height: u32, dpr: f64) -> OcrResult {
    use windows::core::HSTRING;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    let dpr = if dpr.is_finite() && dpr > 0.0 { dpr } else { 1.0 };
    let mut res = OcrResult {
        dpr,
        ..Default::default()
    };
    let Some(expected_len) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        res.error_message = "待识别图像尺寸超出上限".into();
        return res;
    };
    if width == 0 || height == 0 || bgra.len() < expected_len {
        res.error_message = "待识别图像数据为空".into();
        return res;
    }

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let langs = match OcrEngine::AvailableRecognizerLanguages() {
        Ok(l) => l,
        Err(e) => {
            res.error_message = format!("枚举系统 OCR 语言失败: {e}");
            return res;
        }
    };

    let mut engine: Option<OcrEngine> = None;
    let count = langs.Size().unwrap_or(0);
    for i in 0..count {
        if let Ok(lang) = langs.GetAt(i) {
            if let Ok(tag) = lang.LanguageTag() {
                if tag.to_string().to_ascii_lowercase().contains("zh") {
                    if let Ok(e) = OcrEngine::TryCreateFromLanguage(&lang) {
                        engine = Some(e);
                        break;
                    }
                }
            }
        }
    }
    if engine.is_none() {
        engine = OcrEngine::TryCreateFromUserProfileLanguages().ok();
    }
    if engine.is_none() && count > 0 {
        if let Ok(lang) = langs.GetAt(0) {
            engine = OcrEngine::TryCreateFromLanguage(&lang).ok();
        }
    }
    let Some(engine) = engine else {
        res.error_message = "当前 Windows 系统未检测到可用的 OCR 识别语言包".into();
        return res;
    };

    // Adaptive 2x upscale for small screenshots to boost recall, and cap at MaxImageDimension
    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(10_000).max(256) as f64;
    let raw_scale = if width < 1000 || height < 500 { 2.0f64 } else { 1.0f64 };
    let max_allowed_scale = (max_dim / width as f64).min(max_dim / height as f64);
    let scale = raw_scale.min(max_allowed_scale).max(0.01);
    let (proc_buf, pw, ph) = if (scale - 1.0).abs() > 0.01 {
        let nw = (width as f64 * scale).round().clamp(1.0, max_dim) as usize;
        let nh = (height as f64 * scale).round().clamp(1.0, max_dim) as usize;
        let resized = resize_bgra_bilinear(&bgra[..expected_len], width as usize, height as usize, nw, nh);
        if resized.is_empty() {
            res.error_message = "图像缩放失败".into();
            return res;
        }
        (resized, nw as i32, nh as i32)
    } else {
        (bgra[..expected_len].to_vec(), width.min(i32::MAX as u32) as i32, height.min(i32::MAX as u32) as i32)
    };

    let writer = match DataWriter::new() {
        Ok(w) => w,
        Err(e) => {
            res.error_message = format!("创建 WinRT 缓冲失败: {e}");
            return res;
        }
    };
    if let Err(e) = writer.WriteBytes(&proc_buf) {
        res.error_message = format!("写入 WinRT 缓冲失败: {e}");
        return res;
    }
    let buffer = match writer.DetachBuffer() {
        Ok(b) => b,
        Err(e) => {
            res.error_message = format!("分离 WinRT 缓冲失败: {e}");
            return res;
        }
    };
    let bitmap = match SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        pw,
        ph,
        BitmapAlphaMode::Premultiplied,
    ) {
        Ok(bm) => bm,
        Err(e) => {
            res.error_message = format!("创建 SoftwareBitmap 失败: {e}");
            return res;
        }
    };

    let op = match engine.RecognizeAsync(&bitmap) {
        Ok(o) => o,
        Err(e) => {
            res.error_message = format!("启动 Windows OCR 失败: {e}");
            return res;
        }
    };
    let ocr_res = match op.get() {
        Ok(r) => r,
        Err(e) => {
            res.error_message = format!("执行 Windows OCR 失败: {e}");
            return res;
        }
    };

    let mut full_lines = Vec::new();
    if let Ok(lines) = ocr_res.Lines() {
        let n_lines = lines.Size().unwrap_or(0);
        for li in 0..n_lines {
            let Ok(line) = lines.GetAt(li) else { continue };
            let text = line.Text().unwrap_or_else(|_| HSTRING::new()).to_string();
            let mut words = Vec::new();
            let mut line_box = RectI::default();
            if let Ok(ws) = line.Words() {
                let n_words = ws.Size().unwrap_or(0);
                for wi in 0..n_words {
                    let Ok(word) = ws.GetAt(wi) else { continue };
                    let wtext = word.Text().unwrap_or_else(|_| HSTRING::new()).to_string();
                    let r = match word.BoundingRect() {
                        Ok(rc) => rc,
                        Err(_) => continue,
                    };
                    if !r.X.is_finite() || !r.Y.is_finite() || !r.Width.is_finite() || !r.Height.is_finite() {
                        continue;
                    }
                    let rx = r.X as f64 / scale;
                    let ry = r.Y as f64 / scale;
                    let rw = r.Width as f64 / scale;
                    let rh = r.Height as f64 / scale;
                    let phys = RectI::new(rx.round() as i32, ry.round() as i32, rw.round() as i32, rh.round() as i32);
                    let log = RectI::new(
                        (rx / dpr).round() as i32,
                        (ry / dpr).round() as i32,
                        (rw / dpr).round() as i32,
                        (rh / dpr).round() as i32,
                    );
                    line_box = line_box.united(phys);
                    words.push(OcrWord {
                        text: wtext,
                        confidence: 1.0,
                        bounding_box: phys,
                        logical_box: log,
                    });
                }
            }
            let log_line = RectI::new(
                (line_box.x as f64 / dpr).round() as i32,
                (line_box.y as f64 / dpr).round() as i32,
                (line_box.w as f64 / dpr).round() as i32,
                (line_box.h as f64 / dpr).round() as i32,
            );
            res.lines.push(OcrLine {
                text: text.clone(),
                confidence: 1.0,
                bounding_box: line_box,
                logical_box: log_line,
                words,
            });
            full_lines.push(text);
        }
    }

    res.success = true;
    res.full_text = full_lines.join("\n");
    res
}

pub fn recognize_with_engine(engine: &str, bgra: &[u8], width: u32, height: u32, dpr: f64) -> (OcrResult, String) {
    if engine == "RapidOCR" && is_rapidocr_ready() {
        let r = recognize_rapidocr(bgra, width, height, dpr);
        (r, "RapidOCR".into())
    } else {
        #[cfg(windows)]
        {
            let r = recognize_windows_media_ocr(bgra, width, height, dpr);
            (r, "WindowsMedia".into())
        }
        #[cfg(not(windows))]
        {
            let _ = (bgra, width, height, dpr);
            (OcrResult::default(), "WindowsMedia".into())
        }
    }
}

pub fn recognize_auto(bgra: &[u8], width: u32, height: u32, dpr: f64, preferred: &str) -> (OcrResult, String) {
    if preferred == "RapidOCR" && is_rapidocr_ready() {
        return recognize_with_engine("RapidOCR", bgra, width, height, dpr);
    }
    if preferred == "WindowsMedia" {
        return recognize_with_engine("WindowsMedia", bgra, width, height, dpr);
    }
    if is_rapidocr_ready() {
        let r = recognize_rapidocr(bgra, width, height, dpr);
        if r.success {
            return (r, "RapidOCR".into());
        }
    }
    recognize_with_engine("WindowsMedia", bgra, width, height, dpr)
}

pub fn format_ocr_text(raw: &str, merge_paragraphs: bool, remove_spaces: bool) -> String {
    let mut s = raw.replace("\r\n", "\n");
    if merge_paragraphs {
        let mut out = String::new();
        for line in s.lines() {
            let t = line.trim();
            if t.is_empty() {
                if !out.is_empty() && !out.ends_with("\n\n") {
                    out.push_str("\n\n");
                }
            } else {
                if !out.is_empty() && !out.ends_with('\n') {
                    let prev_cjk = out.chars().last().is_some_and(is_cjk);
                    let next_cjk = t.chars().next().is_some_and(is_cjk);
                    if !(prev_cjk && next_cjk) {
                        out.push(' ');
                    }
                }
                out.push_str(t);
            }
        }
        s = out;
    }
    if remove_spaces {
        let chars: Vec<char> = s.chars().collect();
        let mut out = String::with_capacity(s.len());
        for i in 0..chars.len() {
            let ch = chars[i];
            if ch == ' ' || ch == '\t' {
                let prev_cjk = i > 0 && is_cjk(chars[i - 1]);
                let next_cjk = i + 1 < chars.len() && is_cjk(chars[i + 1]);
                if prev_cjk && next_cjk {
                    continue;
                }
            }
            out.push(ch);
        }
        s = out;
    }
    s
}

fn is_cjk(c: char) -> bool {
    let u = c as u32;
    (0x4E00..=0x9FFF).contains(&u) || (0x3000..=0x303F).contains(&u) || (0xFF00..=0xFFEF).contains(&u)
}
