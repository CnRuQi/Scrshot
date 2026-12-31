use serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::char_edit::{OcrLine, OcrResult, OcrWord};
use super::formula::{find_file_recursive, run_command_with_timeout};
use super::image_exporter::save_bgra_image;
use super::paths::{exe_dir, plugin_search_roots, temp_dir, TempFileGuard};
use super::scroll_stitcher::resize_bgra_bilinear;
use super::smart_snapper::RectI;

pub fn find_rapidocr_exe() -> Option<PathBuf> {
    let targets = ["RapidOCR-json.exe", "rapidocr.exe"];
    for root in plugin_search_roots() {
        for sub in ["ocr", "scrshot-plugin-rapidocr-engine", "rapidocr"] {
            let d = root.join(sub);
            for t in targets {
                let c = d.join(t);
                if c.is_file() {
                    return Some(c);
                }
            }
        }
        if let Some(found) = find_file_recursive(&root, &targets) {
            return Some(found);
        }
    }
    let legacy = exe_dir().join("rapidocr/RapidOCR-json.exe");
    if legacy.is_file() {
        return Some(legacy);
    }
    None
}

pub fn is_rapidocr_ready() -> bool {
    find_rapidocr_exe().is_some()
}

pub(crate) fn compute_ocr_scale(width: u32, height: u32, max_dim: f64) -> (bool, usize, usize) {
    let w = width as f64;
    let h = height as f64;
    let raw_scale = if width < 1000 || height < 500 {
        2.0f64
    } else {
        1.0f64
    };
    let max_allowed_scale = (max_dim / w).min(max_dim / h);
    let scale = raw_scale.min(max_allowed_scale).max(0.01);
    let exceeds = w > max_dim || h > max_dim;
    if exceeds || (scale - 1.0).abs() > 0.01 {
        let nw = if exceeds {
            (w * scale).floor().clamp(1.0, max_dim) as usize
        } else {
            (w * scale).round().clamp(1.0, max_dim) as usize
        };
        let nh = if exceeds {
            (h * scale).floor().clamp(1.0, max_dim) as usize
        } else {
            (h * scale).round().clamp(1.0, max_dim) as usize
        };
        (true, nw, nh)
    } else {
        (false, width as usize, height as usize)
    }
}

pub(crate) fn parse_rapidocr_output(
    success: bool,
    stdout_str: &str,
    stderr_str: &str,
    width: u32,
    height: u32,
    dpr: f64,
) -> OcrResult {
    let dpr = if dpr.is_finite() && dpr > 0.0 {
        dpr
    } else {
        1.0
    };
    let mut res = OcrResult {
        dpr,
        ..Default::default()
    };

    if !success {
        let err = stderr_str.trim();
        let out = stdout_str.trim();
        res.error_message = if !err.is_empty() {
            format!("RapidOCR 进程异常退出: {err}")
        } else if !out.is_empty() {
            format!("RapidOCR 进程异常退出: {out}")
        } else {
            "RapidOCR 进程异常退出".into()
        };
        return res;
    }

    // Parse line-by-line from the bottom to avoid matching braces in earlier init logs.
    let parsed_json = stdout_str.lines().rev().find_map(|line| {
        let t = line.trim();
        if !t.starts_with('{') || !t.ends_with('}') {
            return None;
        }
        let v = serde_json::from_str::<Value>(t).ok()?;
        if v.is_object() && (v.get("code").is_some() || v.get("data").is_some()) {
            Some(v)
        } else {
            None
        }
    });

    let Some(root) = parsed_json else {
        res.error_message = stderr_str.trim().to_string();
        if res.error_message.is_empty() {
            res.error_message = "RapidOCR 未返回有效的 JSON 识别结果".into();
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
            let text = block
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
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
                RectI::new(
                    0,
                    0,
                    width.min(i32::MAX as u32) as i32,
                    height.min(i32::MAX as u32) as i32,
                )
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

pub(crate) fn build_rapidocr_model_args(models_dir: &Path) -> Vec<String> {
    let det = models_dir.join("ch_PP-OCRv4_det_infer.onnx");
    let rec = models_dir.join("rec_ch_PP-OCRv4_infer.onnx");
    let keys = if models_dir.join("dict_chinese.txt").is_file() {
        "dict_chinese.txt"
    } else if models_dir.join("ppocr_keys_v1.txt").is_file() {
        "ppocr_keys_v1.txt"
    } else {
        return Vec::new();
    };
    if !det.is_file() || !rec.is_file() {
        return Vec::new();
    }
    let mut args = vec![
        "--models=models".to_string(),
        "--det=ch_PP-OCRv4_det_infer.onnx".to_string(),
    ];
    if models_dir
        .join("ch_ppocr_mobile_v2.0_cls_infer.onnx")
        .is_file()
    {
        args.push("--cls=ch_ppocr_mobile_v2.0_cls_infer.onnx".to_string());
    }
    args.push("--rec=rec_ch_PP-OCRv4_infer.onnx".to_string());
    args.push(format!("--keys={keys}"));
    args
}

fn recognize_rapidocr(bgra: &[u8], width: u32, height: u32, dpr: f64) -> OcrResult {
    let dpr = if dpr.is_finite() && dpr > 0.0 {
        dpr
    } else {
        1.0
    };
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
        res.error_message = "未检测到 RapidOCR 运行组件。\n请在设置 → 插件中心安装。".into();
        return res;
    };

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_png = temp_dir().join(format!(
        "scrshot_rapidocr_{}_{stamp}.png",
        std::process::id()
    ));
    let _temp_guard = TempFileGuard::from_path(temp_png.clone());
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
        cmd.args(build_rapidocr_model_args(&p.join("models")));
        cmd.current_dir(p);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let out = match run_command_with_timeout(
        &mut cmd,
        Duration::from_secs(15),
        8 * 1024 * 1024,
        1024 * 1024,
    ) {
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
    let stderr_str = String::from_utf8_lossy(&out.stderr);
    parse_rapidocr_output(out.success, &stdout_str, &stderr_str, width, height, dpr)
}

#[cfg(windows)]
fn ensure_winrt_mta() {
    use std::sync::Once;
    use windows::Win32::System::Com::CoIncrementMTAUsage;

    // Keep the process implicit MTA alive for the lifetime of the process so
    // windows-core's static FactoryCache pointers never dangle after DLL unload,
    // without changing the calling thread's apartment (safe on UI STA threads).
    static MTA_ONCE: Once = Once::new();
    MTA_ONCE.call_once(|| unsafe {
        let _ = CoIncrementMTAUsage();
    });
}

#[cfg(windows)]
pub fn is_windows_ocr_ready() -> bool {
    use windows::Media::Ocr::OcrEngine;

    ensure_winrt_mta();

    OcrEngine::AvailableRecognizerLanguages()
        .ok()
        .is_some_and(|l| l.Size().unwrap_or(0) > 0)
        || OcrEngine::TryCreateFromUserProfileLanguages().is_ok()
}

#[cfg(not(windows))]
pub fn is_windows_ocr_ready() -> bool {
    false
}

pub fn select_ocr_engine(preferred: &str, rapid_ok: bool, win_ocr_ok: bool) -> &'static str {
    if preferred == "WindowsMedia" {
        if win_ocr_ok {
            "WindowsMedia"
        } else if rapid_ok {
            "RapidOCR"
        } else {
            "WindowsMedia"
        }
    } else if rapid_ok {
        "RapidOCR"
    } else {
        "WindowsMedia"
    }
}

#[cfg(windows)]
fn recognize_windows_media_ocr(bgra: &[u8], width: u32, height: u32, dpr: f64) -> OcrResult {
    use windows::core::HSTRING;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    let dpr = if dpr.is_finite() && dpr > 0.0 {
        dpr
    } else {
        1.0
    };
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

    ensure_winrt_mta();

    let mut engine: Option<OcrEngine> = None;
    if let Ok(langs) = OcrEngine::AvailableRecognizerLanguages() {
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
    } else {
        engine = OcrEngine::TryCreateFromUserProfileLanguages().ok();
    }
    let Some(engine) = engine else {
        res.error_message = "Windows 缺少 OCR 语言包，请在系统设置的「时间和语言」中安装。".into();
        return res;
    };

    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(10_000).max(256) as f64;
    let (should_resize, nw, nh) = compute_ocr_scale(width, height, max_dim);
    let (proc_buf, pw, ph) = if should_resize {
        let resized = resize_bgra_bilinear(
            &bgra[..expected_len],
            width as usize,
            height as usize,
            nw,
            nh,
        );
        if resized.is_empty() {
            res.error_message = "图像缩放失败".into();
            return res;
        }
        (resized, nw as i32, nh as i32)
    } else {
        (
            bgra[..expected_len].to_vec(),
            width.min(i32::MAX as u32) as i32,
            height.min(i32::MAX as u32) as i32,
        )
    };
    let sx = pw as f64 / width as f64;
    let sy = ph as f64 / height as f64;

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
                    if !r.X.is_finite()
                        || !r.Y.is_finite()
                        || !r.Width.is_finite()
                        || !r.Height.is_finite()
                    {
                        continue;
                    }
                    let rx = r.X as f64 / sx;
                    let ry = r.Y as f64 / sy;
                    let rw = r.Width as f64 / sx;
                    let rh = r.Height as f64 / sy;
                    let phys = RectI::new(
                        rx.round() as i32,
                        ry.round() as i32,
                        rw.round() as i32,
                        rh.round() as i32,
                    );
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

pub fn recognize_with_engine(
    engine: &str,
    bgra: &[u8],
    width: u32,
    height: u32,
    dpr: f64,
) -> (OcrResult, String) {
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

pub fn recognize_auto(
    bgra: &[u8],
    width: u32,
    height: u32,
    dpr: f64,
    preferred: &str,
) -> (OcrResult, String) {
    let rapid_ok = is_rapidocr_ready();
    let win_ok = is_windows_ocr_ready();
    let primary = select_ocr_engine(preferred, rapid_ok, win_ok);
    let (res, used) = recognize_with_engine(primary, bgra, width, height, dpr);
    if !res.success {
        if primary == "WindowsMedia" && rapid_ok {
            let fb = recognize_rapidocr(bgra, width, height, dpr);
            if fb.success {
                return (fb, "RapidOCR".into());
            }
        } else if primary == "RapidOCR" && win_ok {
            #[cfg(windows)]
            {
                let fb = recognize_windows_media_ocr(bgra, width, height, dpr);
                if fb.success {
                    return (fb, "WindowsMedia".into());
                }
            }
        }
    }
    (res, used)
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
        let mut i = 0usize;
        while i < chars.len() {
            if chars[i] == ' ' || chars[i] == '\t' {
                let start = i;
                while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
                    i += 1;
                }
                let prev_cjk = start > 0 && is_cjk(chars[start - 1]);
                let next_cjk = i < chars.len() && is_cjk(chars[i]);
                if !(prev_cjk && next_cjk) {
                    for &ch in &chars[start..i] {
                        out.push(ch);
                    }
                }
            } else {
                out.push(chars[i]);
                i += 1;
            }
        }
        s = out;
    }
    s
}

fn is_cjk(c: char) -> bool {
    let u = c as u32;
    (0x4E00..=0x9FFF).contains(&u)
        || (0x3000..=0x303F).contains(&u)
        || (0xFF00..=0xFFEF).contains(&u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compute_ocr_scale_edge() {
        let (resized, nw, nh) = compute_ocr_scale(2620, 1000, 2600.0);
        assert!(resized);
        assert!(nw <= 2600 && nh <= 2600);
        let (resized_small, sw, sh) = compute_ocr_scale(400, 200, 2600.0);
        assert!(resized_small);
        assert_eq!((sw, sh), (800, 400));
    }

    #[test]
    fn test_parse_rapidocr_output() {
        let fail = parse_rapidocr_output(false, "usage error", "", 100, 100, 1.0);
        assert!(!fail.success && fail.error_message.contains("usage error"));

        let with_logs = "init {ignored}\n{\"code\":100,\"data\":[{\"text\":\"你好\",\"score\":0.99,\"box\":[[10,20],[50,20],[50,40],[10,40]]}]}\n";
        let ok = parse_rapidocr_output(true, with_logs, "", 100, 100, 1.0);
        assert!(ok.success);
        assert_eq!(ok.full_text, "你好");

        let empty = parse_rapidocr_output(true, "{\"code\":101,\"data\":[]}", "", 100, 100, 1.0);
        assert!(empty.success && empty.full_text.is_empty());

        let garbage = parse_rapidocr_output(true, "not json", "", 100, 100, 1.0);
        assert!(!garbage.success);
    }

    #[test]
    fn test_format_ocr_text_multi_spaces() {
        assert_eq!(
            format_ocr_text("你   \t  好  world", false, true),
            "你好  world"
        );
    }

    #[test]
    fn test_select_ocr_engine() {
        assert_eq!(select_ocr_engine("WindowsMedia", true, false), "RapidOCR");
        assert_eq!(
            select_ocr_engine("WindowsMedia", true, true),
            "WindowsMedia"
        );
        assert_eq!(
            select_ocr_engine("WindowsMedia", false, false),
            "WindowsMedia"
        );
        assert_eq!(select_ocr_engine("RapidOCR", true, true), "RapidOCR");
        assert_eq!(select_ocr_engine("RapidOCR", false, true), "WindowsMedia");
        assert_eq!(select_ocr_engine("", true, false), "RapidOCR");
    }

    #[test]
    fn test_build_rapidocr_model_args() {
        let tmp = temp_dir().join(format!("scrshot_rapid_args_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        assert!(build_rapidocr_model_args(&tmp).is_empty());

        std::fs::write(tmp.join("ch_PP-OCRv4_det_infer.onnx"), b"d").unwrap();
        std::fs::write(tmp.join("rec_ch_PP-OCRv4_infer.onnx"), b"r").unwrap();
        std::fs::write(tmp.join("ppocr_keys_v1.txt"), b"k").unwrap();
        assert_eq!(
            build_rapidocr_model_args(&tmp),
            vec![
                "--models=models",
                "--det=ch_PP-OCRv4_det_infer.onnx",
                "--rec=rec_ch_PP-OCRv4_infer.onnx",
                "--keys=ppocr_keys_v1.txt",
            ]
        );

        std::fs::write(tmp.join("ch_ppocr_mobile_v2.0_cls_infer.onnx"), b"c").unwrap();
        std::fs::write(tmp.join("dict_chinese.txt"), b"k2").unwrap();
        assert_eq!(
            build_rapidocr_model_args(&tmp),
            vec![
                "--models=models",
                "--det=ch_PP-OCRv4_det_infer.onnx",
                "--cls=ch_ppocr_mobile_v2.0_cls_infer.onnx",
                "--rec=rec_ch_PP-OCRv4_infer.onnx",
                "--keys=dict_chinese.txt",
            ]
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(windows)]
    #[test]
    fn test_windows_ocr_repeated_calls_across_threads_no_crash() {
        let _ready = is_windows_ocr_ready();
        let bgra = vec![255u8; 64 * 32 * 4];
        for _ in 0..2 {
            let buf = bgra.clone();
            let handle = std::thread::spawn(move || {
                recognize_with_engine("WindowsMedia", &buf, 64, 32, 1.0)
            });
            let (res, eng) = handle.join().expect("worker thread must not crash");
            assert_eq!(eng, "WindowsMedia");
            assert!(res.dpr.is_finite());
        }
    }
}
