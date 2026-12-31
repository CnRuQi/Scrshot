use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::paths::portable_config_path;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_DOWNLOAD_THREADS: u8 = 4;
pub const MIN_DOWNLOAD_THREADS: u8 = 1;
pub const MAX_DOWNLOAD_THREADS: u8 = 16;

/// Qt QSettings::IniFormat compatible INI store that preserves unknown sections/keys.
#[derive(Debug, Clone, Default)]
pub struct IniFile {
    sections: BTreeMap<String, BTreeMap<String, String>>,
    section_order: Vec<String>,
}

impl IniFile {
    pub fn load_default() -> Self {
        Self::load_from_path(&portable_config_path())
    }

    pub fn load_from_path(path: &Path) -> Self {
        const MAX_INI_BYTES: u64 = 4 * 1024 * 1024;
        let Ok(meta) = fs::metadata(path) else {
            return Self::default();
        };
        if !meta.is_file() || meta.len() > MAX_INI_BYTES {
            return Self::default();
        }
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        let content = String::from_utf8_lossy(&bytes);
        Self::parse(&content)
    }

    pub fn parse(content: &str) -> Self {
        let mut ini = Self::default();
        let mut current_section = String::from("General");
        let text = content.strip_prefix('\u{feff}').unwrap_or(content);

        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix('[') {
                if let Some(end) = rest.find(']') {
                    current_section = rest[..end].trim().to_string();
                    ini.ensure_section(&current_section);
                }
                continue;
            }
            if let Some(eq) = line.find('=') {
                let key = line[..eq].trim().to_string();
                let raw_val = line[eq + 1..].trim();
                let val = unescape_qt_ini_value(raw_val);
                if !key.is_empty() {
                    ini.set(&current_section, &key, val);
                }
            }
        }
        ini
    }

    pub fn serialize(&self) -> String {
        let mut out = String::new();
        let mut emitted = Vec::new();

        for sec in &self.section_order {
            if let Some(map) = self.sections.get(sec) {
                if !map.is_empty() {
                    Self::write_section(&mut out, sec, map);
                    emitted.push(sec.as_str());
                }
            }
        }
        for (sec, map) in &self.sections {
            if !map.is_empty() && !emitted.contains(&sec.as_str()) {
                Self::write_section(&mut out, sec, map);
            }
        }
        out
    }

    fn write_section(out: &mut String, section: &str, map: &BTreeMap<String, String>) {
        if !out.is_empty() {
            out.push_str("\r\n");
        }
        out.push('[');
        out.push_str(section);
        out.push_str("]\r\n");
        for (k, v) in map {
            out.push_str(k);
            out.push('=');
            out.push_str(&escape_qt_ini_value(v));
            out.push_str("\r\n");
        }
    }

    pub fn save_default(&self) -> std::io::Result<()> {
        self.save_to_path(&portable_config_path())
    }

    pub fn save_to_path(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("scrshot.ini");
        let tmp = parent.join(format!("{file_name}.{}.{stamp}.tmp", std::process::id()));
        let payload = self.serialize();

        {
            let mut f = fs::File::create(&tmp)?;
            if let Err(e) = f.write_all(payload.as_bytes()).and_then(|()| f.sync_all()) {
                drop(f);
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }

        let mut last_err = None;
        for attempt in 0..5 {
            match fs::rename(&tmp, path) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last_err = Some(e);
                    if attempt < 4 {
                        std::thread::sleep(std::time::Duration::from_millis(12));
                    }
                }
            }
        }
        let _ = fs::remove_file(&tmp);
        Err(last_err.unwrap_or_else(|| std::io::Error::other("atomic rename failed")))
    }

    fn ensure_section(&mut self, section: &str) {
        if !self.sections.contains_key(section) {
            self.sections.insert(section.to_string(), BTreeMap::new());
            self.section_order.push(section.to_string());
        }
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.sections.get(section)?.get(key).map(|s| s.as_str())
    }

    pub fn get_string(&self, section: &str, key: &str, default: &str) -> String {
        self.get(section, key)
            .map(|s| s.to_string())
            .unwrap_or_else(|| default.to_string())
    }

    pub fn get_bool(&self, section: &str, key: &str, default: bool) -> bool {
        match self
            .get(section, key)
            .map(|s| s.trim().to_ascii_lowercase())
        {
            Some(ref v) if v == "true" || v == "1" || v == "yes" || v == "on" => true,
            Some(ref v) if v == "false" || v == "0" || v == "no" || v == "off" => false,
            _ => default,
        }
    }

    pub fn get_i32(&self, section: &str, key: &str, default: i32) -> i32 {
        self.get(section, key)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(default)
    }

    pub fn get_u16(&self, section: &str, key: &str, default: u16) -> u16 {
        self.get(section, key)
            .and_then(|s| s.trim().parse::<u16>().ok())
            .unwrap_or(default)
    }

    pub fn set(&mut self, section: &str, key: &str, value: impl Into<String>) {
        self.ensure_section(section);
        if let Some(map) = self.sections.get_mut(section) {
            map.insert(key.to_string(), value.into());
        }
    }

    pub fn set_bool(&mut self, section: &str, key: &str, value: bool) {
        self.set(section, key, if value { "true" } else { "false" });
    }

    pub fn set_i32(&mut self, section: &str, key: &str, value: i32) {
        self.set(section, key, value.to_string());
    }

    pub fn remove(&mut self, section: &str, key: &str) {
        if let Some(map) = self.sections.get_mut(section) {
            map.remove(key);
        }
    }
}

fn unescape_qt_ini_value(raw: &str) -> String {
    let trimmed = raw.trim();
    // Strip matching outer double quotes used by QSettings for values containing commas/semicolons/backslashes
    let inner = if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };

    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek().copied() {
                Some('\\') => {
                    chars.next();
                    out.push('\\');
                }
                Some('n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('r') => {
                    chars.next();
                    out.push('\r');
                }
                Some('t') => {
                    chars.next();
                    out.push('\t');
                }
                Some('"') => {
                    chars.next();
                    out.push('"');
                }
                Some('0') => {
                    chars.next();
                    // Never materialize an embedded NUL from untrusted config values;
                    // embedded NULs truncate Win32 UTF-16 strings and filesystem paths.
                    out.push('\\');
                    out.push('0');
                }
                Some('x') => {
                    // Qt \xXXXX unicode escape (supports UTF-16 surrogate pairs for emoji/CJK ext-B).
                    let look: String = chars.clone().skip(1).take(4).collect();
                    if look.len() == 4 && look.chars().all(|c| c.is_ascii_hexdigit()) {
                        if let Ok(code) = u32::from_str_radix(&look, 16) {
                            if (0xD800..=0xDBFF).contains(&code) {
                                let rest: String = chars.clone().skip(5).take(6).collect();
                                if let Some(hex) = rest.strip_prefix("\\x").filter(|h| {
                                    h.len() == 4 && h.chars().all(|c| c.is_ascii_hexdigit())
                                }) {
                                    if let Ok(low) = u32::from_str_radix(hex, 16) {
                                        if (0xDC00..=0xDFFF).contains(&low) {
                                            let combined =
                                                0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                                            if let Some(uc) = char::from_u32(combined) {
                                                for _ in 0..11 {
                                                    chars.next();
                                                }
                                                out.push(uc);
                                                continue;
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(uc) = char::from_u32(code) {
                                for _ in 0..5 {
                                    chars.next();
                                }
                                out.push(uc);
                                continue;
                            }
                        }
                    }
                    out.push('\\');
                }
                _ => {
                    // Preserve raw Windows path backslashes (e.g. D:\Pictures\Shot)
                    out.push('\\');
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn escape_qt_ini_value(val: &str) -> String {
    let needs_quotes = val.contains(',')
        || val.contains(';')
        || val.contains('#')
        || val.starts_with(' ')
        || val.ends_with(' ');
    let mut escaped = String::with_capacity(val.len());
    for ch in val.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            '"' => escaped.push_str("\\\""),
            _ => escaped.push(ch),
        }
    }
    if needs_quotes {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyConfigData {
    pub global_snipping: String,
    pub global_pin: String,
    pub global_full_screen: String,

    pub snipping_select_all: String,
    pub snipping_undo: String,
    pub snipping_pin: String,
    pub snipping_confirm: String,
    pub snipping_save: String,
    pub snipping_ocr: String,
    pub snipping_cancel: String,

    pub tool_rect: String,
    pub tool_arrow: String,
    pub tool_pencil: String,
    pub tool_text: String,
    pub tool_mosaic: String,
    pub tool_char_edit: String,

    pub pin_close: String,
    pub pin_ocr: String,
    pub pin_copy: String,
    pub pin_save: String,
}

impl Default for HotkeyConfigData {
    fn default() -> Self {
        Self {
            global_snipping: "F1".into(),
            global_pin: "F3".into(),
            global_full_screen: "F2".into(),
            snipping_select_all: "Ctrl+A".into(),
            snipping_undo: "Ctrl+Z".into(),
            snipping_pin: "F3".into(),
            snipping_confirm: "Return".into(),
            snipping_save: "Ctrl+S".into(),
            snipping_ocr: "Ctrl+O".into(),
            snipping_cancel: "Esc".into(),
            tool_rect: "R".into(),
            tool_arrow: "A".into(),
            tool_pencil: "P".into(),
            tool_text: "T".into(),
            tool_mosaic: "M".into(),
            tool_char_edit: "E".into(),
            pin_close: "Esc".into(),
            pin_ocr: "Ctrl+O".into(),
            pin_copy: "Ctrl+C".into(),
            pin_save: "Ctrl+S".into(),
        }
    }
}

impl HotkeyConfigData {
    pub fn load_from(ini: &IniFile) -> Self {
        let d = Self::default();
        Self {
            global_snipping: ini.get_string("Hotkey", "Snipping", &d.global_snipping),
            global_pin: ini.get_string("Hotkey", "Pin", &d.global_pin),
            global_full_screen: ini.get_string("Hotkey", "FullScreen", &d.global_full_screen),
            snipping_select_all: ini.get_string(
                "Hotkey",
                "SnippingSelectAll",
                &d.snipping_select_all,
            ),
            snipping_undo: ini.get_string("Hotkey", "SnippingUndo", &d.snipping_undo),
            snipping_pin: ini.get_string("Hotkey", "SnippingPin", &d.snipping_pin),
            snipping_confirm: ini.get_string("Hotkey", "SnippingConfirm", &d.snipping_confirm),
            snipping_save: ini.get_string("Hotkey", "SnippingSave", &d.snipping_save),
            snipping_ocr: ini.get_string("Hotkey", "SnippingOcr", &d.snipping_ocr),
            snipping_cancel: ini.get_string("Hotkey", "SnippingCancel", &d.snipping_cancel),
            tool_rect: ini.get_string("Hotkey", "ToolRect", &d.tool_rect),
            tool_arrow: ini.get_string("Hotkey", "ToolArrow", &d.tool_arrow),
            tool_pencil: ini.get_string("Hotkey", "ToolPencil", &d.tool_pencil),
            tool_text: ini.get_string("Hotkey", "ToolText", &d.tool_text),
            tool_mosaic: ini.get_string("Hotkey", "ToolMosaic", &d.tool_mosaic),
            tool_char_edit: ini.get_string("Hotkey", "ToolCharEdit", &d.tool_char_edit),
            pin_close: ini.get_string("Hotkey", "PinClose", &d.pin_close),
            pin_ocr: ini.get_string("Hotkey", "PinOcr", &d.pin_ocr),
            pin_copy: ini.get_string("Hotkey", "PinCopy", &d.pin_copy),
            pin_save: ini.get_string("Hotkey", "PinSave", &d.pin_save),
        }
    }

    pub fn save_into(&self, ini: &mut IniFile) {
        ini.set("Hotkey", "Snipping", &self.global_snipping);
        ini.set("Hotkey", "Pin", &self.global_pin);
        ini.set("Hotkey", "FullScreen", &self.global_full_screen);
        ini.set("Hotkey", "SnippingSelectAll", &self.snipping_select_all);
        ini.set("Hotkey", "SnippingUndo", &self.snipping_undo);
        ini.set("Hotkey", "SnippingPin", &self.snipping_pin);
        ini.set("Hotkey", "SnippingConfirm", &self.snipping_confirm);
        ini.set("Hotkey", "SnippingSave", &self.snipping_save);
        ini.set("Hotkey", "SnippingOcr", &self.snipping_ocr);
        ini.set("Hotkey", "SnippingCancel", &self.snipping_cancel);
        ini.set("Hotkey", "ToolRect", &self.tool_rect);
        ini.set("Hotkey", "ToolArrow", &self.tool_arrow);
        ini.set("Hotkey", "ToolPencil", &self.tool_pencil);
        ini.set("Hotkey", "ToolText", &self.tool_text);
        ini.set("Hotkey", "ToolMosaic", &self.tool_mosaic);
        ini.set("Hotkey", "ToolCharEdit", &self.tool_char_edit);
        ini.set("Hotkey", "PinClose", &self.pin_close);
        ini.set("Hotkey", "PinOcr", &self.pin_ocr);
        ini.set("Hotkey", "PinCopy", &self.pin_copy);
        ini.set("Hotkey", "PinSave", &self.pin_save);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Auto,
    Light,
    Dark,
}

impl ThemeMode {
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s.trim() {
            "Light" => Self::Light,
            "Dark" => Self::Dark,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyType {
    System = 0,
    Custom = 1,
    Direct = 2,
}

impl ProxyType {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Custom,
            2 => Self::Direct,
            _ => Self::System,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyProtocol {
    Http = 0,
    Socks5 = 1,
}

impl ProxyProtocol {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Socks5,
            _ => Self::Http,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub theme_mode: ThemeMode,
    pub enable_smart_snapping: bool,
    pub text_commit_mode: i32,
    pub formula_preferred_mode: String,
    pub simple_tex_token: String,
    pub proxy_type: ProxyType,
    pub proxy_protocol: ProxyProtocol,
    pub proxy_host: String,
    pub proxy_port: u16,
    pub download_threads: u8,
    pub download_auto_reconnect: bool,
    pub custom_save_dir: String,
    pub last_used_dir: String,
    pub remember_last_dir: bool,
    pub auto_check_update: bool,
    pub auto_start: bool,
    pub silent_start: bool,
    pub ocr_preferred_engine: String,
    pub translation_preferred_mode: String,
    pub hotkeys: HotkeyConfigData,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::Auto,
            enable_smart_snapping: true,
            text_commit_mode: 0,
            formula_preferred_mode: "Online".into(),
            simple_tex_token: String::new(),
            proxy_type: ProxyType::System,
            proxy_protocol: ProxyProtocol::Http,
            proxy_host: "127.0.0.1".into(),
            proxy_port: 7890,
            download_threads: DEFAULT_DOWNLOAD_THREADS,
            download_auto_reconnect: true,
            custom_save_dir: String::new(),
            last_used_dir: String::new(),
            remember_last_dir: true,
            auto_check_update: true,
            auto_start: false,
            silent_start: false,
            ocr_preferred_engine: "RapidOCR".into(),
            translation_preferred_mode: "Online".into(),
            hotkeys: HotkeyConfigData::default(),
        }
    }
}

impl AppConfig {
    pub fn load() -> Self {
        let ini = IniFile::load_default();
        Self::from_ini(&ini)
    }

    pub fn from_ini(ini: &IniFile) -> Self {
        let d = Self::default();
        let host = ini
            .get_string("NetworkProxy", "host", &d.proxy_host)
            .trim()
            .to_string();
        let raw_port = ini.get_u16("NetworkProxy", "port", d.proxy_port);
        let port = if raw_port == 0 {
            d.proxy_port
        } else {
            raw_port
        };
        let ocr_pref = [ini.get("Ocr", "PreferredEngine"), ini.get("Ocr", "Engine")]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .unwrap_or(&d.ocr_preferred_engine)
            .to_string();
        let trans_pref = [
            ini.get("Translation", "PreferredMode"),
            ini.get("Translation", "Engine"),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or(&d.translation_preferred_mode)
        .to_string();
        Self {
            theme_mode: ThemeMode::from_str(&ini.get_string("Theme", "Mode", "Auto")),
            enable_smart_snapping: ini.get_bool(
                "Snapping",
                "EnableSmartSnapping",
                d.enable_smart_snapping,
            ),
            text_commit_mode: ini
                .get_i32("Annotation", "TextCommitMode", d.text_commit_mode)
                .clamp(0, 1),
            formula_preferred_mode: ini.get_string(
                "FormulaOcr",
                "PreferredMode",
                &d.formula_preferred_mode,
            ),
            simple_tex_token: ini
                .get_string("FormulaOcr", "SimpleTexToken", "")
                .trim()
                .to_string(),
            proxy_type: ProxyType::from_i32(ini.get_i32("NetworkProxy", "type", 0)),
            proxy_protocol: ProxyProtocol::from_i32(ini.get_i32("NetworkProxy", "protocol", 0)),
            proxy_host: if host.is_empty() {
                "127.0.0.1".into()
            } else {
                host
            },
            proxy_port: port,
            download_threads: ini
                .get_i32("Download", "Threads", DEFAULT_DOWNLOAD_THREADS as i32)
                .clamp(MIN_DOWNLOAD_THREADS as i32, MAX_DOWNLOAD_THREADS as i32)
                as u8,
            download_auto_reconnect: ini.get_bool(
                "Download",
                "AutoReconnect",
                d.download_auto_reconnect,
            ),
            custom_save_dir: ini
                .get_string("SavePath", "CustomDirectory", "")
                .trim()
                .to_string(),
            last_used_dir: ini
                .get_string("SavePath", "LastUsedDirectory", "")
                .trim()
                .to_string(),
            remember_last_dir: ini.get_bool(
                "SavePath",
                "RememberLastDirectory",
                d.remember_last_dir,
            ),
            auto_check_update: ini.get_bool("Update", "AutoCheckOnStartup", d.auto_check_update),
            auto_start: ini.get_bool("Startup", "AutoStart", d.auto_start),
            silent_start: ini.get_bool("Startup", "SilentStart", d.silent_start),
            ocr_preferred_engine: ocr_pref,
            translation_preferred_mode: trans_pref,
            hotkeys: HotkeyConfigData::load_from(ini),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let mut ini = IniFile::load_default();
        self.write_into(&mut ini);
        ini.save_default()
    }

    pub fn write_into(&self, ini: &mut IniFile) {
        ini.set("Theme", "Mode", self.theme_mode.as_str());
        ini.set_bool(
            "Snapping",
            "EnableSmartSnapping",
            self.enable_smart_snapping,
        );
        ini.set_i32("Annotation", "TextCommitMode", self.text_commit_mode);
        ini.set("FormulaOcr", "PreferredMode", &self.formula_preferred_mode);
        ini.set("FormulaOcr", "SimpleTexToken", self.simple_tex_token.trim());
        ini.set_i32("NetworkProxy", "type", self.proxy_type as i32);
        ini.set_i32("NetworkProxy", "protocol", self.proxy_protocol as i32);
        ini.set("NetworkProxy", "host", self.proxy_host.trim());
        let port = if self.proxy_port == 0 {
            7890
        } else {
            self.proxy_port
        };
        ini.set_i32("NetworkProxy", "port", port as i32);
        ini.set_i32(
            "Download",
            "Threads",
            (self.download_threads as i32)
                .clamp(MIN_DOWNLOAD_THREADS as i32, MAX_DOWNLOAD_THREADS as i32),
        );
        ini.set_bool("Download", "AutoReconnect", self.download_auto_reconnect);
        ini.set("SavePath", "CustomDirectory", self.custom_save_dir.trim());
        ini.set("SavePath", "LastUsedDirectory", self.last_used_dir.trim());
        ini.set_bool("SavePath", "RememberLastDirectory", self.remember_last_dir);
        ini.set_bool("Update", "AutoCheckOnStartup", self.auto_check_update);
        ini.set_bool("Startup", "AutoStart", self.auto_start);
        ini.set_bool("Startup", "SilentStart", self.silent_start);
        ini.set("Ocr", "PreferredEngine", &self.ocr_preferred_engine);
        ini.set("Ocr", "Engine", &self.ocr_preferred_engine);
        ini.set(
            "Translation",
            "PreferredMode",
            &self.translation_preferred_mode,
        );
        ini.set("Translation", "Engine", &self.translation_preferred_mode);
        self.hotkeys.save_into(ini);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_qt_ini_roundtrip_and_unknown_preservation() {
        let sample = "\
[General]
Foo=Bar

[Theme]
Mode=Dark

[SavePath]
CustomDirectory=\"D:\\\\Pictures\\\\My,Shots\"
RememberLastDirectory=false

[Hotkey]
Snipping=Ctrl+Alt+A
ToolRect=R
";
        let mut ini = IniFile::parse(sample);
        assert_eq!(ini.get("General", "Foo"), Some("Bar"));
        let cfg = AppConfig::from_ini(&ini);
        assert_eq!(cfg.theme_mode, ThemeMode::Dark);
        assert_eq!(cfg.custom_save_dir, "D:\\Pictures\\My,Shots");
        assert!(!cfg.remember_last_dir);
        assert_eq!(cfg.hotkeys.global_snipping, "Ctrl+Alt+A");
        assert_eq!(cfg.hotkeys.global_full_screen, "F2");

        let mut cfg2 = cfg.clone();
        cfg2.silent_start = true;
        cfg2.write_into(&mut ini);
        let serialized = ini.serialize();
        let reparsed = IniFile::parse(&serialized);
        assert_eq!(reparsed.get("General", "Foo"), Some("Bar"));
        let cfg3 = AppConfig::from_ini(&reparsed);
        assert!(cfg3.silent_start);
        assert_eq!(cfg3.custom_save_dir, "D:\\Pictures\\My,Shots");
        assert_eq!(cfg3.hotkeys.global_snipping, "Ctrl+Alt+A");
    }

    #[test]
    fn test_unescape_raw_windows_path() {
        let ini = IniFile::parse("[SavePath]\nCustomDirectory=D:\\Users\\Test\\Pics\n");
        assert_eq!(
            ini.get("SavePath", "CustomDirectory"),
            Some("D:\\Users\\Test\\Pics")
        );
    }

    #[test]
    fn test_corrupted_ini_and_defaults() {
        let bad = "\u{feff}[broken\n=novalue\n\"orphan\n[NetworkProxy]\nport=0\ntype=999\nprotocol=-5\n[Annotation]\nTextCommitMode=42\n[Snapping]\nEnableSmartSnapping=maybe\n[Theme]\nMode=Neon\n";
        let ini = IniFile::parse(bad);
        let cfg = AppConfig::from_ini(&ini);
        assert_eq!(cfg.proxy_port, 7890);
        assert_eq!(cfg.proxy_type, ProxyType::System);
        assert_eq!(cfg.proxy_protocol, ProxyProtocol::Http);
        assert_eq!(cfg.text_commit_mode, 1);
        assert!(cfg.enable_smart_snapping);
        assert_eq!(cfg.theme_mode, ThemeMode::Auto);

        let tmp_dir = std::env::temp_dir().join(format!("scrshot_ini_bad_{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp_dir);
        let bad_path = tmp_dir.join("bad.ini");
        fs::write(&bad_path, b"\xff\xfe\n[Theme]\nMode=Light\n").unwrap_or(());
        let loaded = IniFile::load_from_path(&bad_path);
        assert_eq!(loaded.get("Theme", "Mode"), Some("Light"));
        let _ = fs::remove_file(&bad_path);
        let _ = fs::remove_dir(&tmp_dir);
    }

    #[test]
    fn test_atomic_save_replaces_and_leaves_no_tmp() {
        let tmp_dir =
            std::env::temp_dir().join(format!("scrshot_ini_atomic_{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp_dir);
        let target = tmp_dir.join("scrshot.ini");
        let mut ini = IniFile::default();
        ini.set("Theme", "Mode", "Light");
        assert!(ini.save_to_path(&target).is_ok());
        assert_eq!(
            IniFile::load_from_path(&target).get("Theme", "Mode"),
            Some("Light")
        );

        ini.set("Theme", "Mode", "Dark");
        assert!(ini.save_to_path(&target).is_ok());
        assert_eq!(
            IniFile::load_from_path(&target).get("Theme", "Mode"),
            Some("Dark")
        );

        let leftover_tmps: Vec<_> = fs::read_dir(&tmp_dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            leftover_tmps.is_empty(),
            "leftover tmp files: {leftover_tmps:?}"
        );

        let _ = fs::remove_file(&target);
        let _ = fs::remove_dir(&tmp_dir);
    }

    #[test]
    fn test_ocr_default_and_legacy_ini_keys() {
        assert_eq!(AppConfig::default().ocr_preferred_engine, "RapidOCR");

        let legacy_ocr = IniFile::parse("[Ocr]\nEngine=RapidOCR\n");
        assert_eq!(
            AppConfig::from_ini(&legacy_ocr).ocr_preferred_engine,
            "RapidOCR"
        );

        let legacy_trans = IniFile::parse("[Translation]\nEngine=Offline\n");
        assert_eq!(
            AppConfig::from_ini(&legacy_trans).translation_preferred_mode,
            "Offline"
        );
    }

    #[test]
    fn test_download_config_roundtrip_and_clamping() {
        let def = AppConfig::default();
        assert_eq!(def.download_threads, DEFAULT_DOWNLOAD_THREADS);
        assert!(def.download_auto_reconnect);

        let mut ini = IniFile::default();
        let mut cfg = def.clone();
        cfg.download_threads = 8;
        cfg.download_auto_reconnect = false;
        cfg.write_into(&mut ini);

        let reparsed = IniFile::parse(&ini.serialize());
        let loaded = AppConfig::from_ini(&reparsed);
        assert_eq!(loaded.download_threads, 8);
        assert!(!loaded.download_auto_reconnect);

        let low = IniFile::parse("[Download]\nThreads=0\n");
        assert_eq!(
            AppConfig::from_ini(&low).download_threads,
            MIN_DOWNLOAD_THREADS
        );

        let high = IniFile::parse("[Download]\nThreads=99\n");
        assert_eq!(
            AppConfig::from_ini(&high).download_threads,
            MAX_DOWNLOAD_THREADS
        );
    }

    #[test]
    fn test_unescape_qt_surrogate_pair_and_nul_guard() {
        assert_eq!(unescape_qt_ini_value(r"\xD83D\xDE00 ok"), "😀 ok");
        assert_eq!(unescape_qt_ini_value(r"\x4F60\x597D"), "你好");
        let nul = unescape_qt_ini_value(r"a\0b");
        assert!(
            !nul.contains('\0'),
            "INI must not materialize NUL bytes: {nul:?}"
        );
    }
}
