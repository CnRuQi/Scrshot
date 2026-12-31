use super::config::{AppConfig, ThemeMode};

#[derive(Debug, Clone, Copy)]
pub struct MiuixPalette {
    pub is_dark: bool,
    pub canvas: u32,
    pub sidebar: u32,
    pub toolbar: u32,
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
    pub success_pressed: u32,
    pub success_soft: u32,
    pub success_text: u32,
    pub warning: u32,
    pub warning_soft: u32,
    pub warning_text: u32,
    pub danger: u32,
    pub danger_hover: u32,
    pub danger_pressed: u32,
    pub danger_soft: u32,
    pub danger_text: u32,
}

pub const LIGHT_PALETTE: MiuixPalette = MiuixPalette {
    is_dark: false,
    canvas: 0xF5F5F7,
    sidebar: 0xECECF0,
    toolbar: 0xFAFAFC,
    card: 0xFFFFFF,
    card_border: 0xE2E2E8,
    control: 0xF2F2F7,
    control_hover: 0xE5E5EA,
    control_pressed: 0xD8D8DF,
    control_border: 0x86868F,
    divider: 0xE5E5EA,
    text_primary: 0x1D1D1F,
    text_secondary: 0x55555C,
    text_tertiary: 0x65656D,
    primary: 0x0071EB,
    primary_hover: 0x0062CC,
    primary_pressed: 0x0051A8,
    primary_soft: 0xE8F2FF,
    primary_soft_text: 0x005EC4,
    success: 0x188038,
    success_pressed: 0x12662C,
    success_soft: 0xE6F6EC,
    success_text: 0x0F733B,
    warning: 0xB86200,
    warning_soft: 0xFFF3E0,
    warning_text: 0x944D00,
    danger: 0xD92D26,
    danger_hover: 0xBC221C,
    danger_pressed: 0x9E1A15,
    danger_soft: 0xFDECEB,
    danger_text: 0xB71C1C,
};

pub const DARK_PALETTE: MiuixPalette = MiuixPalette {
    is_dark: true,
    canvas: 0x161618,
    sidebar: 0x1C1C20,
    toolbar: 0x1E1E22,
    card: 0x222226,
    card_border: 0x323239,
    control: 0x2C2C32,
    control_hover: 0x36363D,
    control_pressed: 0x41414A,
    control_border: 0x7A7A85,
    divider: 0x303037,
    text_primary: 0xF5F5F7,
    text_secondary: 0xAEAEB6,
    text_tertiary: 0x9797A0,
    primary: 0x0A74E6,
    primary_hover: 0x0864C8,
    primary_pressed: 0x0754AA,
    primary_soft: 0x1A2D4A,
    primary_soft_text: 0x64B2FF,
    success: 0x198240,
    success_pressed: 0x136933,
    success_soft: 0x163322,
    success_text: 0x52DE8A,
    warning: 0xE5951A,
    warning_soft: 0x382812,
    warning_text: 0xFFB94D,
    danger: 0xD4352E,
    danger_hover: 0xBE2923,
    danger_pressed: 0xA3201B,
    danger_soft: 0x3D1C1C,
    danger_text: 0xFF857F,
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
fn read_personalize_dword(value_name: &str) -> Option<u32> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let val_name: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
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
            return Some(data);
        }
    }
    None
}

#[cfg(windows)]
pub fn detect_system_is_dark() -> bool {
    read_personalize_dword("AppsUseLightTheme") == Some(0)
}

#[cfg(not(windows))]
pub fn detect_system_is_dark() -> bool {
    false
}

/// Returns `true` when Windows system animations are disabled (reduced motion preference).
#[cfg(windows)]
pub fn detect_reduce_motion() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION,
    };

    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut i32).cast()),
            Default::default(),
        )
    };
    ok.is_ok() && enabled == 0
}

#[cfg(not(windows))]
pub fn detect_reduce_motion() -> bool {
    false
}

/// Returns `true` when Windows transparency effects are disabled (reduced transparency preference).
#[cfg(windows)]
pub fn detect_reduce_transparency() -> bool {
    read_personalize_dword("EnableTransparency") == Some(0)
}

#[cfg(not(windows))]
pub fn detect_reduce_transparency() -> bool {
    false
}

#[cfg(windows)]
pub fn apply_dark_titlebar(hwnd: windows::Win32::Foundation::HWND, dark: bool) {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};

    let enabled: i32 = if dark { 1 } else { 0 };
    let caption_color: u32 = if dark { 0x00181616 } else { 0x00F7F5F5 };
    let text_color: u32 = if dark { 0x00F7F5F5 } else { 0x001F1D1D };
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

#[cfg(test)]
mod tests {
    use super::*;

    fn linearize(channel: u8) -> f64 {
        let c = channel as f64 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn relative_luminance(rgb: u32) -> f64 {
        let r = ((rgb >> 16) & 0xFF) as u8;
        let g = ((rgb >> 8) & 0xFF) as u8;
        let b = (rgb & 0xFF) as u8;
        0.2126 * linearize(r) + 0.7152 * linearize(g) + 0.0722 * linearize(b)
    }

    fn contrast_ratio(fg: u32, bg: u32) -> f64 {
        let l1 = relative_luminance(fg);
        let l2 = relative_luminance(bg);
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn assert_palette_wcag_aa(name: &str, p: MiuixPalette) {
        let text_pairs = [
            ("text_primary on canvas", p.text_primary, p.canvas),
            ("text_primary on sidebar", p.text_primary, p.sidebar),
            ("text_primary on toolbar", p.text_primary, p.toolbar),
            ("text_primary on card", p.text_primary, p.card),
            ("text_primary on control", p.text_primary, p.control),
            ("text_secondary on canvas", p.text_secondary, p.canvas),
            ("text_secondary on sidebar", p.text_secondary, p.sidebar),
            ("text_secondary on card", p.text_secondary, p.card),
            ("text_secondary on control", p.text_secondary, p.control),
            ("text_tertiary on canvas", p.text_tertiary, p.canvas),
            ("text_tertiary on sidebar", p.text_tertiary, p.sidebar),
            ("text_tertiary on card", p.text_tertiary, p.card),
            ("text_tertiary on control", p.text_tertiary, p.control),
            ("white on primary", 0xFFFFFF, p.primary),
            ("white on primary_hover", 0xFFFFFF, p.primary_hover),
            ("white on primary_pressed", 0xFFFFFF, p.primary_pressed),
            (
                "primary_soft_text on primary_soft",
                p.primary_soft_text,
                p.primary_soft,
            ),
            ("primary_soft_text on card", p.primary_soft_text, p.card),
            ("primary_soft_text on canvas", p.primary_soft_text, p.canvas),
            (
                "primary_soft_text on sidebar",
                p.primary_soft_text,
                p.sidebar,
            ),
            ("white on success", 0xFFFFFF, p.success),
            ("white on success_pressed", 0xFFFFFF, p.success_pressed),
            (
                "success_text on success_soft",
                p.success_text,
                p.success_soft,
            ),
            ("success_text on card", p.success_text, p.card),
            (
                "warning_text on warning_soft",
                p.warning_text,
                p.warning_soft,
            ),
            ("warning_text on card", p.warning_text, p.card),
            ("white on danger", 0xFFFFFF, p.danger),
            ("white on danger_hover", 0xFFFFFF, p.danger_hover),
            ("white on danger_pressed", 0xFFFFFF, p.danger_pressed),
            ("danger_text on danger_soft", p.danger_text, p.danger_soft),
            ("danger_text on control", p.danger_text, p.control),
            ("danger_text on card", p.danger_text, p.card),
        ];
        for (label, fg, bg) in text_pairs {
            let r = contrast_ratio(fg, bg);
            assert!(
                r >= 4.5,
                "{name}: text pair '{label}' (#{fg:06X} on #{bg:06X}) ratio {r:.2}:1 < 4.5:1"
            );
        }

        let ui_pairs = [
            ("control_border on card", p.control_border, p.card),
            ("control_border on control", p.control_border, p.control),
            ("primary on card", p.primary, p.card),
            ("danger on card", p.danger, p.card),
            ("success on card", p.success, p.card),
        ];
        for (label, fg, bg) in ui_pairs {
            let r = contrast_ratio(fg, bg);
            assert!(
                r >= 3.0,
                "{name}: non-text pair '{label}' (#{fg:06X} on #{bg:06X}) ratio {r:.2}:1 < 3.0:1"
            );
        }
    }

    #[test]
    fn test_palettes_meet_wcag_aa_contrast() {
        assert_palette_wcag_aa("LIGHT", LIGHT_PALETTE);
        assert_palette_wcag_aa("DARK", DARK_PALETTE);
    }
}
