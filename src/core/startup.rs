use super::config::AppConfig;
use super::paths::exe_path;

pub fn build_autostart_command_for(exe: &str, silent: bool) -> String {
    if silent {
        format!("\"{exe}\" --silent")
    } else {
        format!("\"{exe}\"")
    }
}

pub fn build_autostart_command() -> String {
    let exe = exe_path().to_string_lossy().replace('/', "\\");
    let cfg = AppConfig::load();
    build_autostart_command_for(&exe, cfg.silent_start)
}

pub fn extract_exe_from_run_command(cmd: &str) -> String {
    let t = cmd.trim();
    if let Some(rest) = t.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return rest[..end].trim().to_string();
        }
    }
    t.split_whitespace().next().unwrap_or("").trim().to_string()
}

#[cfg(windows)]
fn read_run_value() -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
        REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
    };

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let value_name: Vec<u16> = "Scrshot\0".encode_utf16().collect();
    let mut hkey = HKEY::default();
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    }
    .is_err()
    {
        return None;
    }

    let mut reg_type = REG_VALUE_TYPE(0);
    let mut data_size = 0u32;
    let res = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(value_name.as_ptr()),
            None,
            Some(&mut reg_type),
            None,
            Some(&mut data_size),
        )
    };
    if res.is_err() || data_size == 0 || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ) {
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        return None;
    }

    let wchar_count = (data_size as usize).div_ceil(2);
    let mut buf = vec![0u16; wchar_count + 1];
    let mut actual_size = data_size;
    let res2 = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(value_name.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(buf.as_mut_ptr().cast::<u8>()),
            Some(&mut actual_size),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if res2.is_err() || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ) {
        return None;
    }
    let len = (actual_size as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..len])
        .trim_matches('\0')
        .trim()
        .to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(windows)]
pub fn is_auto_start_enabled() -> bool {
    read_run_value().is_some()
}

#[cfg(windows)]
fn write_run_value(cmd: &str) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let value_name: Vec<u16> = "Scrshot\0".encode_utf16().collect();
    let mut hkey = HKEY::default();
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
    };
    if rc.is_err() {
        return Err(format!("无法打开开机自启注册表项 (错误码 {})", rc.0));
    }
    let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_slice = unsafe {
        std::slice::from_raw_parts(
            wide.as_ptr().cast::<u8>(),
            wide.len() * std::mem::size_of::<u16>(),
        )
    };
    let set_rc = unsafe {
        RegSetValueExW(
            hkey,
            PCWSTR(value_name.as_ptr()),
            Some(0),
            REG_SZ,
            Some(byte_slice),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if set_rc.is_err() {
        return Err(format!("无法写入开机自启注册表项 (错误码 {})", set_rc.0));
    }
    Ok(())
}

#[cfg(windows)]
pub fn set_auto_start_enabled(enable: bool) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE,
    };

    if enable {
        let cmd = build_autostart_command();
        write_run_value(&cmd)?;
    } else {
        let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
            .encode_utf16()
            .collect();
        let value_name: Vec<u16> = "Scrshot\0".encode_utf16().collect();
        let mut hkey = HKEY::default();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                Some(0),
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
        };
        if rc.is_err() {
            return Err(format!("无法打开开机自启注册表项 (错误码 {})", rc.0));
        }
        let del_rc = unsafe { RegDeleteValueW(hkey, PCWSTR(value_name.as_ptr())) };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if del_rc.is_err() && del_rc != ERROR_FILE_NOT_FOUND {
            return Err(format!("无法移除开机自启注册表项 (错误码 {})", del_rc.0));
        }
    }

    let mut cfg = AppConfig::load();
    cfg.auto_start = enable;
    let _ = cfg.save();
    Ok(())
}

#[cfg(windows)]
pub fn sync_auto_start_command_if_enabled() {
    let cfg = AppConfig::load();
    if !cfg.auto_start {
        return;
    }
    let Some(existing) = read_run_value() else {
        return;
    };
    let existing_exe = extract_exe_from_run_command(&existing)
        .replace('/', "\\")
        .to_ascii_lowercase();
    let current_exe = exe_path()
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    if existing_exe != current_exe {
        return;
    }
    let cmd = build_autostart_command();
    let _ = write_run_value(&cmd);
}

#[cfg(not(windows))]
pub fn is_auto_start_enabled() -> bool {
    AppConfig::load().auto_start
}

#[cfg(not(windows))]
pub fn set_auto_start_enabled(enable: bool) -> Result<(), String> {
    let mut cfg = AppConfig::load();
    cfg.auto_start = enable;
    cfg.save().map_err(|e| e.to_string())
}

#[cfg(not(windows))]
pub fn sync_auto_start_command_if_enabled() {}

pub fn is_silent_start_enabled() -> bool {
    AppConfig::load().silent_start
}

pub fn set_silent_start_enabled(enable: bool) {
    let mut cfg = AppConfig::load();
    cfg.silent_start = enable;
    let _ = cfg.save();
    sync_auto_start_command_if_enabled();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_builder() {
        assert_eq!(
            build_autostart_command_for(r"C:\Apps\scrshot.exe", false),
            "\"C:\\Apps\\scrshot.exe\""
        );
        assert_eq!(
            build_autostart_command_for(r"C:\Apps\scrshot.exe", true),
            "\"C:\\Apps\\scrshot.exe\" --silent"
        );
    }

    #[test]
    fn test_extract_exe_from_run_command() {
        assert_eq!(
            extract_exe_from_run_command(r#""D:\Program Files\Scrshot\scrshot.exe" --silent"#),
            r"D:\Program Files\Scrshot\scrshot.exe"
        );
        assert_eq!(
            extract_exe_from_run_command(r#"D:\Scrshot\scrshot.exe --silent"#),
            r"D:\Scrshot\scrshot.exe"
        );
    }
}
