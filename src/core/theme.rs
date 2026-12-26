use super::config::{AppConfig, ThemeMode};

#[derive(Debug, Clone, Copy)]
pub struct MiuixPalette {
    pub is_dark: bool,
    pub canvas: u32,
    pub card: u32,
    pub card_border: u32,
    pub control: u32,
    pub control_hover: u32,
    pub control_pressed: u32,
    pub control_border: u32,
    pub divider: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_tertiary: u32,
    pub primary: u32,
    pub primary_hover: u32,
    pub primary_pressed: u32,
    pub primary_soft: u32,
    pub primary_soft_text: u32,
    pub success: u32,
    pub success_soft: u32,
    pub warning: u32,
    pub danger: u32,
    pub danger_hover: u32,
    pub danger_soft: u32,
}

pub const LIGHT_PALETTE: MiuixPalette = MiuixPalette {
    is_dark: false,
    canvas: 0xF7F7F7,
    card: 0xFFFFFF,
    card_border: 0xEAEAEF,
    control: 0xF0F0F3,
    control_hover: 0xE5E5EA,
    control_pressed: 0xDCDCE2,
    control_border: 0x85858E,
    divider: 0xEBEBEF,
    text_primary: 0x1A1A1A,
    text_secondary: 0x666666,
    text_tertiary: 0x737373,
    primary: 0x246FE6,
    primary_hover: 0x1C5ECC,
    primary_pressed: 0x164EB0,
    primary_soft: 0xEBF3FF,
    primary_soft_text: 0x1D66DB,
    success: 0x1AAD6E,
    success_soft: 0xE8F8F0,
    warning: 0xE88B00,
    danger: 0xE53935,
    danger_hover: 0xD32F2F,
    danger_soft: 0xFDECEC,
};

pub const DARK_PALETTE: MiuixPalette = MiuixPalette {
    is_dark: true,
    canvas: 0x0D0D0F,
    card: 0x1C1C1E,
    card_border: 0x2C2C30,
    control: 0x262629,
    control_hover: 0x323236,
    control_pressed: 0x3B3B40,
    control_border: 0x70707A,
    divider: 0x2C2C30,
    text_primary: 0xF2F2F5,
    text_secondary: 0xA0A0A8,
    text_tertiary: 0x8E8E98,
    primary: 0x256CE0,
    primary_hover: 0x1E5CC4,
    primary_pressed: 0x184DA8,
    primary_soft: 0x1A2B48,
    primary_soft_text: 0x7DB4FF,
    success: 0x34C782,
    success_soft: 0x133325,
    warning: 0xF5A623,
    danger: 0xF25C58,
    danger_hover: 0xE04844,
    danger_soft: 0x3A1B1C,
};

pub fn palette_for(is_dark: bool) -> MiuixPalette {
    if is_dark {
        DARK_PALETTE
    } else {
        LIGHT_PALETTE
    }
}

pub fn is_dark_mode(mode: ThemeMode) -> bool {
    match mode {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::Auto => detect_system_is_dark(),
    }
}

pub fn current_is_dark() -> bool {
    let cfg = AppConfig::load();
    is_dark_mode(cfg.theme_mode)
}

#[cfg(windows)]
pub fn detect_system_is_dark() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ};

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let val_name: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut hkey = HKEY::default();
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    };
    if rc.is_ok() {
        let mut data = 1u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let q = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                None,
                None,
                Some((&mut data as *mut u32).cast::<u8>()),
                Some(&mut size),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if q.is_ok() {
            return data == 0;
        }
    }
    false
}

#[cfg(not(windows))]
pub fn detect_system_is_dark() -> bool {
    false
}

#[cfg(windows)]
pub fn apply_dark_titlebar(hwnd: windows::Win32::Foundation::HWND, dark: bool) {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};

    let enabled: i32 = if dark { 1 } else { 0 };
    let caption_color: u32 = if dark { 0x000F0D0D } else { 0x00F7F7F7 };
    let text_color: u32 = if dark { 0x00F5F2F2 } else { 0x001A1A1A };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(20),
            (&enabled as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(19),
            (&enabled as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(35),
            (&caption_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(36),
            (&text_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Enable dark/light native Win32 popup menus via undocumented uxtheme ordinals #135/#136 (best-effort).
#[cfg(windows)]
pub fn apply_uxtheme_menu_mode(dark: bool) {
    use std::sync::OnceLock;
    use windows::core::PCSTR;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

    type SetPreferredAppModeFn = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemesFn = unsafe extern "system" fn();

    static PROCS: OnceLock<(Option<SetPreferredAppModeFn>, Option<FlushMenuThemesFn>)> =
        OnceLock::new();

    let &(set_mode, flush_themes) = PROCS.get_or_init(|| unsafe {
        let Ok(hmod) = LoadLibraryA(PCSTR(c"uxtheme.dll".as_ptr().cast())) else {
            return (None, None);
        };
        let set_mode = GetProcAddress(hmod, PCSTR(135usize as *const u8))
            .map(|p| std::mem::transmute::<_, SetPreferredAppModeFn>(p));
        let flush_themes = GetProcAddress(hmod, PCSTR(136usize as *const u8))
            .map(|p| std::mem::transmute::<_, FlushMenuThemesFn>(p));
        (set_mode, flush_themes)
    });

    unsafe {
        if let Some(func) = set_mode {
            // 2 = ForceDark, 3 = ForceLight
            let _ = func(if dark { 2 } else { 3 });
        }
        if let Some(flush) = flush_themes {
            flush();
        }
    }
}

pub fn argb(rgb: u32, alpha: u8) -> (u8, u8, u8, u8) {
    let r = ((rgb >> 16) & 0xFF) as u8;
    let g = ((rgb >> 8) & 0xFF) as u8;
    let b = (rgb & 0xFF) as u8;
    (r, g, b, alpha)
}
