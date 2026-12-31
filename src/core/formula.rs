use regex::Regex;
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::config::AppConfig;
use super::image_exporter::{encode_bgra_jpeg_bytes, save_bgra_image};
use super::paths::{plugin_search_roots, temp_dir, TempFileGuard};
use super::proxy::build_ureq_agent;

#[derive(Debug, Clone, Default)]
pub struct FormulaOcrResult {
    pub success: bool,
    pub is_auth_error: bool,
    pub is_offline: bool,
    pub error_message: String,
    pub latex: String,
    pub engine_name: String,
    pub elapsed_ms: u64,
}

pub fn to_block_markdown(latex: &str) -> String {
    let t = latex.trim();
    if t.is_empty() {
        String::new()
    } else {
        format!("$$\n{t}\n$$")
    }
}

pub(crate) struct ProcessOutput {
    pub(crate) success: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    #[allow(dead_code)]
    pub(crate) stdout_truncated: bool,
}

fn drain_pipe_capped<R: Read>(mut reader: R, cap: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let rem = cap.saturating_sub(out.len());
                if rem > 0 {
                    out.extend_from_slice(&buf[..n.min(rem)]);
                }
                if n > rem {
                    truncated = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    (out, truncated)
}

#[cfg(windows)]
pub(crate) struct ProcessJobGuard(windows::Win32::Foundation::HANDLE);

// Windows kernel HANDLEs can be closed from any thread; ownership of the handle moves with the guard.
#[cfg(windows)]
unsafe impl Send for ProcessJobGuard {}

#[cfg(windows)]
impl ProcessJobGuard {
    pub(crate) fn attach(child: &std::process::Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        unsafe {
            let job = CreateJobObjectW(None, None).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .is_err()
            {
                let _ = CloseHandle(job);
                return None;
            }
            let proc_handle = windows::Win32::Foundation::HANDLE(child.as_raw_handle() as _);
            if AssignProcessToJobObject(job, proc_handle).is_err() {
                let _ = CloseHandle(job);
                return None;
            }
            Some(Self(job))
        }
    }
}

#[cfg(windows)]
impl Drop for ProcessJobGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Runs a child process with timeout while continuously draining stdout/stderr on helper
/// threads so >64KB output never deadlocks the pipe. Uses a Win32 Job Object to clean up
/// the whole process tree on timeout/drop. Returns `Err((true, _))` on timeout.
pub(crate) fn run_command_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
    max_stdout: usize,
    max_stderr: usize,
) -> Result<ProcessOutput, (bool, String)> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| (false, e.to_string()))?;
    #[cfg(windows)]
    let _job = ProcessJobGuard::attach(&child);

    let (out_tx, out_rx) = std::sync::mpsc::channel();
    let (err_tx, err_rx) = std::sync::mpsc::channel();

    if let Some(stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            let _ = out_tx.send(drain_pipe_capped(stdout, max_stdout));
        });
    } else {
        let _ = out_tx.send((Vec::new(), false));
    }

    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            let _ = err_tx.send(drain_pipe_capped(stderr, max_stderr));
        });
    } else {
        let _ = err_tx.send((Vec::new(), false));
    }

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err((true, "进程执行超时".to_string()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err((false, e.to_string()));
            }
        }
    };

    let (stdout, stdout_truncated) = out_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    let (stderr, _) = err_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();

    Ok(ProcessOutput {
        success: status.success(),
        stdout,
        stderr,
        stdout_truncated,
    })
}

pub(crate) fn read_http_string_capped(
    resp: ureq::Response,
    max_bytes: usize,
) -> Result<String, String> {
    let mut buf = Vec::new();
    resp.into_reader()
        .take(max_bytes as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取响应失败: {e}"))?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

pub(crate) fn sanitize_filename_token(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    let mut prev_dot = false;
    for c in raw.chars() {
        if out.len() >= 64 {
            break;
        }
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
            out.push(c);
            prev_dot = false;
        } else if c == '.' && !prev_dot {
            out.push(c);
            prev_dot = true;
        }
    }
    let trimmed = out.trim_matches('.');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn to_word_mathml(latex: &str) -> String {
    let t = latex.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("<math")) {
        return t.to_string();
    }
    let body = convert_latex_to_mathml_body(t);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\">\n  <mrow>\n    {body}\n  </mrow>\n</math>"
    )
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn wrap_plain_text_segment(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    static PART_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let Some(re) = PART_RE.get_or_init(|| Regex::new(r"(\d+)|([a-zA-Z]+)|([+\-=<>&()\[\]])").ok())
    else {
        return escape_xml(text);
    };
    let mut out = String::with_capacity(text.len() * 2);
    let mut last = 0usize;
    for cap in re.captures_iter(text) {
        let Some(m) = cap.get(0) else { continue };
        if m.start() > last {
            out.push_str(&escape_xml(&text[last..m.start()]));
        }
        if let Some(d) = cap.get(1) {
            out.push_str("<mn>");
            out.push_str(d.as_str());
            out.push_str("</mn>");
        } else if let Some(id) = cap.get(2) {
            out.push_str("<mi>");
            out.push_str(id.as_str());
            out.push_str("</mi>");
        } else if let Some(op) = cap.get(3) {
            out.push_str("<mo>");
            out.push_str(&escape_xml(op.as_str()));
            out.push_str("</mo>");
        }
        last = m.end();
    }
    if last < text.len() {
        out.push_str(&escape_xml(&text[last..]));
    }
    out
}

fn symbol_lookup(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "\\alpha" => "&#x03B1;",
        "\\beta" => "&#x03B2;",
        "\\gamma" => "&#x03B3;",
        "\\delta" => "&#x03B4;",
        "\\epsilon" => "&#x03B5;",
        "\\zeta" => "&#x03B6;",
        "\\eta" => "&#x03B7;",
        "\\theta" => "&#x03B8;",
        "\\iota" => "&#x03B9;",
        "\\kappa" => "&#x03BA;",
        "\\lambda" => "&#x03BB;",
        "\\mu" => "&#x03BC;",
        "\\nu" => "&#x03BD;",
        "\\xi" => "&#x03BE;",
        "\\pi" => "&#x03C0;",
        "\\rho" => "&#x03C1;",
        "\\sigma" => "&#x03C3;",
        "\\tau" => "&#x03C4;",
        "\\upsilon" => "&#x03C5;",
        "\\phi" => "&#x03C6;",
        "\\chi" => "&#x03C7;",
        "\\psi" => "&#x03C8;",
        "\\omega" => "&#x03C9;",
        "\\Gamma" => "&#x0393;",
        "\\Delta" => "&#x0394;",
        "\\Theta" => "&#x0398;",
        "\\Lambda" => "&#x039B;",
        "\\Xi" => "&#x039E;",
        "\\Pi" => "&#x03A0;",
        "\\Sigma" => "&#x03A3;",
        "\\Upsilon" => "&#x03A5;",
        "\\Phi" => "&#x03A6;",
        "\\Psi" => "&#x03A8;",
        "\\Omega" => "&#x03A9;",
        "\\infty" => "&#x221E;",
        "\\pm" => "&#x00B1;",
        "\\times" => "&#x00D7;",
        "\\div" => "&#x00F7;",
        "\\cdot" => "&#x22C5;",
        "\\neq" => "&#x2260;",
        "\\leq" => "&#x2264;",
        "\\geq" => "&#x2265;",
        "\\approx" => "&#x2248;",
        "\\forall" => "&#x2200;",
        "\\exists" => "&#x2203;",
        "\\in" => "&#x2208;",
        "\\notin" => "&#x2209;",
        "\\subset" => "&#x2282;",
        "\\subseteq" => "&#x2286;",
        "\\cup" => "&#x222A;",
        "\\cap" => "&#x2229;",
        "\\to" | "\\rightarrow" => "&#x2192;",
        "\\leftarrow" => "&#x2190;",
        "\\Leftarrow" => "&#x21D0;",
        "\\Rightarrow" => "&#x21D2;",
        "\\sum" => "&#x2211;",
        "\\prod" => "&#x220F;",
        "\\int" => "&#x222B;",
        "\\oint" => "&#x222E;",
        "\\partial" => "&#x2202;",
        "\\nabla" => "&#x2207;",
        _ => return None,
    })
}

fn convert_latex_to_mathml_body(latex: &str) -> String {
    static CMD_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static SPACE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static FRAC_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static ROOTN_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static SQRT_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static SUB_SUP_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static SUP_SUB_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static SUB_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static SUP_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static XML_TOK_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static MT_RE: OnceLock<Option<Regex>> = OnceLock::new();

    // 1. \text{...} with balanced braces so nested groups like \text{\frac{1}{2}} stay intact
    let mut s = String::with_capacity(latex.len());
    let mut rest = latex;
    while let Some(pos) = rest.find("\\text{") {
        s.push_str(&rest[..pos]);
        let after = &rest[pos + "\\text{".len()..];
        let mut depth = 1usize;
        let mut close_idx = None;
        for (i, ch) in after.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        close_idx = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(end) = close_idx {
            let inner = &after[..end];
            if !inner.is_empty() {
                s.push_str("<mtext>");
                s.push_str(&escape_xml(inner));
                s.push_str("</mtext>");
            }
            rest = &after[end + 1..];
        } else {
            s.push_str("\\text{");
            rest = after;
        }
    }
    s.push_str(rest);

    // 2. Symbol commands (skip <mtext>...</mtext>)
    if let Some(cmd_re) =
        CMD_RE.get_or_init(|| Regex::new(r"(?s)(<mtext>.*?</mtext>)|(\\[a-zA-Z]+)").ok())
    {
        let mut out = String::with_capacity(s.len());
        let mut last = 0usize;
        for cap in cmd_re.captures_iter(&s) {
            if cap.get(1).is_some() {
                continue;
            }
            if let Some(cmd_m) = cap.get(2) {
                if let Some(ent) = symbol_lookup(cmd_m.as_str()) {
                    out.push_str(&s[last..cmd_m.start()]);
                    out.push_str("<mo>");
                    out.push_str(ent);
                    out.push_str("</mo>");
                    last = cmd_m.end();
                }
            }
        }
        out.push_str(&s[last..]);
        s = out;
    }

    // 3. Spacing commands (no lookahead needed in Rust regex crate)
    if let Some(space_re) = SPACE_RE
        .get_or_init(|| Regex::new(r"(?s)(<mtext>.*?</mtext>)|(\\[,;!])|(\\(?:quad|qquad))\b").ok())
    {
        let mut out = String::with_capacity(s.len());
        let mut last = 0usize;
        for cap in space_re.captures_iter(&s) {
            if cap.get(1).is_some() {
                continue;
            }
            let Some(m) = cap.get(0) else { continue };
            out.push_str(&s[last..m.start()]);
            out.push(' ');
            last = m.end();
        }
        out.push_str(&s[last..]);
        s = out;
    }

    // Stash <mtext>...</mtext> before structural regex passes so text like \text{\frac{1}{2}} is untouched.
    let mut mtexts: Vec<String> = Vec::new();
    if let Some(mt_re) = MT_RE.get_or_init(|| Regex::new(r"(?s)<mtext>.*?</mtext>").ok()) {
        let mut buf = String::with_capacity(s.len());
        let mut last = 0usize;
        for m in mt_re.find_iter(&s) {
            buf.push_str(&s[last..m.start()]);
            let token = format!("\u{E000}MT{}\u{E001}", mtexts.len());
            mtexts.push(m.as_str().to_string());
            buf.push_str(&token);
            last = m.end();
        }
        buf.push_str(&s[last..]);
        s = buf;
    }

    // 4. Nested \frac, \sqrt[n]{}, \sqrt{}, and braced/unbraced subscripts/superscripts in one fixed-point loop
    let frac_re = FRAC_RE.get_or_init(|| Regex::new(r"\\frac\{([^{}]+)\}\{([^{}]+)\}").ok());
    let rootn_re = ROOTN_RE.get_or_init(|| Regex::new(r"\\sqrt\[([^{}\]]+)\]\{([^{}]+)\}").ok());
    let sqrt_re = SQRT_RE.get_or_init(|| Regex::new(r"\\sqrt\{([^{}]+)\}").ok());
    let sub_sup_re = SUB_SUP_RE.get_or_init(|| Regex::new(r"([a-zA-Z0-9]+|<m[a-z]+>[^<]+</m[a-z]+>)_(?:\{([^{}]+)\}|(<m[a-z]+>[^<]+</m[a-z]+>|[a-zA-Z0-9]))\^(?:\{([^{}]+)\}|(<m[a-z]+>[^<]+</m[a-z]+>|[a-zA-Z0-9]))").ok());
    let sup_sub_re = SUP_SUB_RE.get_or_init(|| Regex::new(r"([a-zA-Z0-9]+|<m[a-z]+>[^<]+</m[a-z]+>)\^(?:\{([^{}]+)\}|(<m[a-z]+>[^<]+</m[a-z]+>|[a-zA-Z0-9]))_(?:\{([^{}]+)\}|(<m[a-z]+>[^<]+</m[a-z]+>|[a-zA-Z0-9]))").ok());
    let sub_re = SUB_RE.get_or_init(|| Regex::new(r"([a-zA-Z0-9]+|<m[a-z]+>[^<]+</m[a-z]+>)_(?:\{([^{}]+)\}|(<m[a-z]+>[^<]+</m[a-z]+>|[a-zA-Z0-9]))").ok());
    let sup_re = SUP_RE.get_or_init(|| Regex::new(r"([a-zA-Z0-9]+|<m[a-z]+>[^<]+</m[a-z]+>)\^(?:\{([^{}]+)\}|(<m[a-z]+>[^<]+</m[a-z]+>|[a-zA-Z0-9]))").ok());
    for _ in 0..32 {
        let prev = s.clone();
        if let Some(r) = sub_sup_re {
            s = r
                .replace_all(
                    &s,
                    "<msubsup><mrow>$1</mrow><mrow>$2$3</mrow><mrow>$4$5</mrow></msubsup>",
                )
                .into_owned();
        }
        if let Some(r) = sup_sub_re {
            s = r
                .replace_all(
                    &s,
                    "<msubsup><mrow>$1</mrow><mrow>$4$5</mrow><mrow>$2$3</mrow></msubsup>",
                )
                .into_owned();
        }
        if let Some(r) = sub_re {
            s = r
                .replace_all(&s, "<msub><mrow>$1</mrow><mrow>$2$3</mrow></msub>")
                .into_owned();
        }
        if let Some(r) = sup_re {
            s = r
                .replace_all(&s, "<msup><mrow>$1</mrow><mrow>$2$3</mrow></msup>")
                .into_owned();
        }
        if let Some(r) = frac_re {
            s = r
                .replace_all(&s, "<mfrac><mrow>$1</mrow><mrow>$2</mrow></mfrac>")
                .into_owned();
        }
        if let Some(r) = rootn_re {
            s = r
                .replace_all(&s, "<mroot><mrow>$2</mrow><mrow>$1</mrow></mroot>")
                .into_owned();
        }
        if let Some(r) = sqrt_re {
            s = r
                .replace_all(&s, "<msqrt><mrow>$1</mrow></msqrt>")
                .into_owned();
        }
        if s == prev {
            break;
        }
    }

    for (i, mt) in mtexts.iter().enumerate() {
        let token = format!("\u{E000}MT{i}\u{E001}");
        s = s.replace(&token, mt);
    }

    // 6. Wrap plain text segments outside generated MathML tags
    let Some(tok_re) = XML_TOK_RE.get_or_init(|| {
        Regex::new(r"(?s)(<mtext>.*?</mtext>|<mo>&#x[0-9A-Fa-f]+;</mo>|</?(?:mfrac|msqrt|mroot|msubsup|msub|msup|mrow|mtext|mo|mi|mn)>)").ok()
    }) else {
        return wrap_plain_text_segment(&s);
    };
    let mut final_out = String::with_capacity(s.len() * 2);
    let mut last = 0usize;
    for cap in tok_re.captures_iter(&s) {
        let (Some(m), Some(tok)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        if m.start() > last {
            final_out.push_str(&wrap_plain_text_segment(&s[last..m.start()]));
        }
        final_out.push_str(tok.as_str());
        last = m.end();
    }
    if last < s.len() {
        final_out.push_str(&wrap_plain_text_segment(&s[last..]));
    }
    final_out
}

fn find_offline_formula_exe() -> Option<PathBuf> {
    let targets = ["rapid_latex_ocr.exe", "latex_ocr.exe", "latex-ocr.exe"];
    for root in plugin_search_roots() {
        for sub in ["latex_ocr", "scrshot-plugin-latex-ocr"] {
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
    None
}

pub fn find_file_recursive(root: &Path, targets: &[&str]) -> Option<PathBuf> {
    fn inner(root: &Path, targets: &[&str], depth: usize) -> Option<PathBuf> {
        if depth > 8 || !root.is_dir() {
            return None;
        }
        let entries = fs::read_dir(root).ok()?;
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            if ft.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if targets.iter().any(|t| name.eq_ignore_ascii_case(t)) {
                        return Some(p);
                    }
                }
            } else if ft.is_dir() {
                subdirs.push(p);
            }
        }
        for sub in subdirs {
            if let Some(found) = inner(&sub, targets, depth + 1) {
                return Some(found);
            }
        }
        None
    }
    inner(root, targets, 0)
}

pub fn is_offline_formula_ready() -> bool {
    find_offline_formula_exe().is_some()
}

fn strip_dollar_wrappers(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 4 && t.starts_with("$$") && t.ends_with("$$") {
        t[2..t.len() - 2].trim().to_string()
    } else if t.len() >= 2 && t.starts_with('$') && t.ends_with('$') {
        t[1..t.len() - 1].trim().to_string()
    } else {
        t.to_string()
    }
}

pub fn recognize_formula(
    bgra: &[u8],
    width: u32,
    height: u32,
    preferred_mode: &str,
    cfg: &AppConfig,
) -> FormulaOcrResult {
    let start = Instant::now();
    if preferred_mode == "Offline" {
        return if is_offline_formula_ready() {
            recognize_offline(bgra, width, height, start)
        } else {
            FormulaOcrResult {
                success: false,
                error_message: "未检测到本地离线公式识别插件 (RapidLaTeXOCR)。\n可前往托盘【插件中心】一键下载安装，或切换为【在线云端通道】。".into(),
                engine_name: "本地离线插件".into(),
                elapsed_ms: start.elapsed().as_millis() as u64,
                ..Default::default()
            }
        };
    }

    let token = cfg.simple_tex_token.trim();
    if token.is_empty() {
        if is_offline_formula_ready() {
            return recognize_offline(bgra, width, height, start);
        }
        return FormulaOcrResult {
            success: false,
            is_auth_error: true,
            error_message: "在线识别需要 SimpleTeX Token。\n可在右上角配置，或安装离线识别插件。"
                .into(),
            engine_name: "在线云端通道".into(),
            elapsed_ms: start.elapsed().as_millis() as u64,
            ..Default::default()
        };
    }

    let online_res = recognize_online(bgra, width, height, token, cfg, start);
    if online_res.success {
        return online_res;
    }
    if is_offline_formula_ready() {
        return recognize_offline(bgra, width, height, start);
    }
    online_res
}

fn recognize_online(
    bgra: &[u8],
    width: u32,
    height: u32,
    token: &str,
    cfg: &AppConfig,
    start: Instant,
) -> FormulaOcrResult {
    let mut res = FormulaOcrResult {
        engine_name: "在线云端通道 (高速)".into(),
        ..Default::default()
    };
    let jpeg = match encode_bgra_jpeg_bytes(bgra, width, height, 92) {
        Ok(b) => b,
        Err(e) => {
            res.error_message = e;
            res.elapsed_ms = start.elapsed().as_millis() as u64;
            return res;
        }
    };

    let boundary = format!(
        "----ScrshotBoundary{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    );
    let mut body = Vec::with_capacity(jpeg.len() + 256);
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"formula.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n").as_bytes());
    body.extend_from_slice(&jpeg);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let agent = build_ureq_agent(cfg, 9);
    let resp = agent
        .post("https://server.simpletex.cn/api/latex_ocr")
        .set(
            "User-Agent",
            &format!("Scrshot-FormulaOCR/{}", crate::core::config::APP_VERSION),
        )
        .set("token", token)
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        )
        .send_bytes(&body);

    res.elapsed_ms = start.elapsed().as_millis() as u64;
    let text = match resp {
        Ok(r) => read_http_string_capped(r, 2 * 1024 * 1024).unwrap_or_default(),
        Err(ureq::Error::Status(code, r)) => {
            if code == 401 || code == 403 {
                res.is_auth_error = true;
                res.error_message = format!(
                    "SimpleTeX 授权失败（HTTP {code}）。\n请检查 Token，或使用离线识别插件。"
                );
            } else {
                res.error_message = format!(
                    "云端请求失败 (HTTP {code}): {}",
                    read_http_string_capped(r, 64 * 1024).unwrap_or_default()
                );
            }
            return res;
        }
        Err(e) => {
            res.error_message = format!("网络请求失败: {e}");
            return res;
        }
    };

    let Ok(val) = serde_json::from_str::<Value>(&text) else {
        res.error_message = "云端返回解析失败 (非合法 JSON 数据)".into();
        return res;
    };
    let status = val.get("status").and_then(|v| v.as_bool()).unwrap_or(false);
    if !status && val.get("error").is_some() {
        res.error_message = val
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("云端公式提取异常")
            .to_string();
        return res;
    }
    let raw_latex = val
        .get("res")
        .and_then(|r| r.get("latex"))
        .and_then(|v| v.as_str())
        .or_else(|| val.get("latex").and_then(|v| v.as_str()))
        .unwrap_or("")
        .trim();
    if raw_latex.is_empty() {
        res.error_message = "未在选区中检测到有效数学公式".into();
        return res;
    }
    let latex = strip_dollar_wrappers(raw_latex);
    res.success = true;
    res.latex = latex;
    res
}

fn recognize_offline(bgra: &[u8], width: u32, height: u32, start: Instant) -> FormulaOcrResult {
    let mut res = FormulaOcrResult {
        is_offline: true,
        engine_name: "本地离线插件 (RapidLaTeX)".into(),
        ..Default::default()
    };
    let Some(exe) = find_offline_formula_exe() else {
        res.error_message = "未找到离线公式插件可执行文件。".into();
        res.elapsed_ms = start.elapsed().as_millis() as u64;
        return res;
    };

    if width == 0
        || height == 0
        || (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .is_none_or(|need| bgra.len() < need)
    {
        res.error_message = "待识别图像数据无效。".into();
        res.elapsed_ms = start.elapsed().as_millis() as u64;
        return res;
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_png = temp_dir().join(format!(
        "scrshot_formula_{}_{}.png",
        std::process::id(),
        stamp
    ));
    let _temp_guard = TempFileGuard::from_path(temp_png.clone());

    // Downscale oversized formulas before passing to plugin
    let (save_buf, save_w, save_h) = if width > 1600 || height > 800 {
        let ratio = (1600.0 / width as f64).min(800.0 / height as f64);
        let nw = (width as f64 * ratio).round().max(1.0) as usize;
        let nh = (height as f64 * ratio).round().max(1.0) as usize;
        let resized = super::scroll_stitcher::resize_bgra_bilinear(
            bgra,
            width as usize,
            height as usize,
            nw,
            nh,
        );
        if resized.is_empty() {
            res.error_message = "公式图像缩放失败。".into();
            res.elapsed_ms = start.elapsed().as_millis() as u64;
            return res;
        }
        (resized, nw as u32, nh as u32)
    } else {
        (bgra.to_vec(), width, height)
    };

    if let Err(e) = save_bgra_image(&save_buf, save_w, save_h, &temp_png) {
        res.error_message = format!("临时图像写入失败: {e}");
        res.elapsed_ms = start.elapsed().as_millis() as u64;
        return res;
    }

    let mut cmd = Command::new(&exe);
    cmd.arg("--image").arg(&temp_png);
    if let Some(parent) = exe.parent() {
        cmd.current_dir(parent);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let output = match run_command_with_timeout(
        &mut cmd,
        Duration::from_secs(6),
        4 * 1024 * 1024,
        512 * 1024,
    ) {
        Ok(o) => o,
        Err((true, _)) => {
            res.error_message = "选区内未检测到有效的数学公式 (识别超时)。".into();
            res.elapsed_ms = start.elapsed().as_millis() as u64;
            return res;
        }
        Err((false, _)) => {
            res.error_message = "离线公式识别引擎启动异常。".into();
            res.elapsed_ms = start.elapsed().as_millis() as u64;
            return res;
        }
    };
    res.elapsed_ms = start.elapsed().as_millis() as u64;

    if !output.success {
        res.error_message = "选区内未检测到有效的数学公式。".into();
        return res;
    }

    let out_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let raw_latex = match serde_json::from_str::<Value>(&out_str) {
        Ok(v) => v
            .get("latex")
            .and_then(|l| l.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        Err(_) => out_str,
    };

    if raw_latex.is_empty() {
        res.error_message = "选区内未检测到有效的数学公式。".into();
        return res;
    }

    let latex = strip_dollar_wrappers(&raw_latex);
    res.success = true;
    res.latex = latex;
    res
}

pub fn render_formula_png(latex: &str, cfg: &AppConfig) -> Result<Vec<u8>, String> {
    let t = latex.trim();
    if t.is_empty() {
        return Err("公式为空".into());
    }
    let encoded = percent_encode(&format!("\\dpi{{300}} {t}"));
    let url = format!("https://latex.codecogs.com/png.latex?{encoded}");
    let agent = build_ureq_agent(cfg, 6);
    let resp = agent
        .get(&url)
        .set(
            "User-Agent",
            &format!(
                "Scrshot-FormulaRenderer/{}",
                crate::core::config::APP_VERSION
            ),
        )
        .call()
        .map_err(|e| format!("渲染请求失败: {e}"))?;
    let mut data = Vec::new();
    resp.into_reader()
        .take(5 * 1024 * 1024)
        .read_to_end(&mut data)
        .map_err(|e| format!("读取渲染图失败: {e}"))?;
    if data.len() < 16 || !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("渲染服务未返回有效 PNG 图像".into());
    }
    Ok(data)
}

pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_latex_to_mathml() {
        let ml = to_word_mathml(r"\int_0^\infty \frac{\alpha + \text{a<b}}{\sqrt{x^{2}+1}}");
        assert!(ml.contains("<mfrac>"));
        assert!(ml.contains("<msubsup>"));
        assert!(ml.contains("<msqrt>"));
        assert!(ml.contains("<msup>"));
        assert!(ml.contains("&#x222B;"));
        assert!(ml.contains("&#x221E;"));
        assert!(ml.contains("&#x03B1;"));
        assert!(ml.contains("<mtext>a&lt;b</mtext>"));
        assert!(!ml.contains("&#x2208;t"), "\\in must not corrupt \\int");

        let protected = to_word_mathml(r"\text{\frac{1}{2}}");
        assert!(protected.contains("<mtext>\\frac{1}{2}</mtext>"));
        assert!(!protected.contains("<mfrac>"));
    }

    #[test]
    fn test_mathml_multibyte_prefix_and_sanitize() {
        let ml = to_word_mathml("你好公式");
        assert!(ml.contains("你好公式"));
        assert_eq!(sanitize_filename_token("../2.0.1?x=1", "0.0.0"), "2.0.1x1");
        assert_eq!(sanitize_filename_token("...", "fallback"), "fallback");
    }

    #[cfg(windows)]
    #[test]
    fn test_run_command_large_output_no_deadlock() {
        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::Out.WriteLine('A' * 131072); [Console]::Error.WriteLine('E' * 98304)",
        ]);
        let res = run_command_with_timeout(&mut cmd, Duration::from_secs(10), 200_000, 150_000);
        let out = res.expect("command should not deadlock on >64KB stdout/stderr");
        assert!(out.success);
        assert!(
            out.stdout.len() >= 131_072,
            "stdout len={}",
            out.stdout.len()
        );
        assert!(
            out.stderr.len() >= 98_304,
            "stderr len={}",
            out.stderr.len()
        );
    }
}
