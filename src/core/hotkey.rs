/// Cross-platform hotkey parsing and Win32 modifier/VK mapping.
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyCombo {
    pub modifiers: u32,
    pub vk: u32,
}

pub fn parse_hotkey(seq: &str) -> Option<KeyCombo> {
    let trimmed = seq.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut modifiers = 0u32;
    let mut vk: Option<u32> = None;

    for raw_part in trimmed.split('+') {
        let part = raw_part.trim();
        if part.is_empty() {
            continue;
        }
        let lower = part.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => modifiers |= MOD_CONTROL,
            "alt" => modifiers |= MOD_ALT,
            "shift" => modifiers |= MOD_SHIFT,
            "meta" | "win" | "super" => modifiers |= MOD_WIN,
            _ => {
                if vk.is_some() {
                    return None;
                }
                let parsed = parse_key_token(&lower)?;
                vk = Some(parsed);
            }
        }
    }

    vk.map(|code| KeyCombo {
        modifiers,
        vk: code,
    })
}

fn parse_key_token(lower: &str) -> Option<u32> {
    if lower.len() == 1 {
        let b = lower.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Some((b.to_ascii_uppercase()) as u32);
        }
        if b.is_ascii_digit() {
            return Some(b as u32);
        }
    }
    if let Some(num) = lower.strip_prefix('f') {
        if let Ok(n) = num.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x70 + (n - 1)); // VK_F1..VK_F24
            }
        }
    }
    match lower {
        "esc" | "escape" => Some(0x1B),
        "tab" => Some(0x09),
        "back" | "backspace" => Some(0x08),
        "return" | "enter" => Some(0x0D),
        "ins" | "insert" => Some(0x2D),
        "del" | "delete" => Some(0x2E),
        "pause" => Some(0x13),
        "print" | "printscreen" | "prtsc" | "snapshot" => Some(0x2C),
        "clear" => Some(0x0C),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "left" => Some(0x25),
        "up" => Some(0x26),
        "right" => Some(0x27),
        "down" => Some(0x28),
        "pgup" | "pageup" | "prior" => Some(0x21),
        "pgdown" | "pagedown" | "next" => Some(0x22),
        "space" => Some(0x20),
        "minus" | "-" => Some(0xBD),
        "equal" | "=" => Some(0xBB),
        "plus" => Some(0xBB),
        "comma" | "," => Some(0xBC),
        "period" | "." => Some(0xBE),
        "slash" | "/" => Some(0xBF),
        _ => {
            if let Some(hex) = lower
                .strip_prefix("key(0x")
                .and_then(|s| s.strip_suffix(')'))
            {
                u32::from_str_radix(hex, 16)
                    .ok()
                    .filter(|&v| v > 0 && v <= 0xFF)
            } else {
                None
            }
        }
    }
}

pub fn format_hotkey(combo: KeyCombo) -> String {
    let mut parts = Vec::new();
    if combo.modifiers & MOD_CONTROL != 0 {
        parts.push("Ctrl".to_string());
    }
    if combo.modifiers & MOD_ALT != 0 {
        parts.push("Alt".to_string());
    }
    if combo.modifiers & MOD_SHIFT != 0 {
        parts.push("Shift".to_string());
    }
    if combo.modifiers & MOD_WIN != 0 {
        parts.push("Meta".to_string());
    }
    parts.push(vk_to_name(combo.vk));
    parts.join("+")
}

fn vk_to_name(vk: u32) -> String {
    match vk {
        0x41..=0x5A | 0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x1B => "Esc".into(),
        0x09 => "Tab".into(),
        0x08 => "Backspace".into(),
        0x0D => "Return".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x13 => "Pause".into(),
        0x2C => "Print".into(),
        0x0C => "Clear".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x21 => "PgUp".into(),
        0x22 => "PgDown".into(),
        0x20 => "Space".into(),
        0xBD => "-".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        _ => format!("Key({vk:#x})"),
    }
}

pub fn matches_hotkey(vk: u32, modifiers: u32, seq: &str) -> bool {
    let Some(target) = parse_hotkey(seq) else {
        return false;
    };
    if matches!(vk, 0x10 | 0x11 | 0x12 | 0xA0..=0xA5 | 0x5B | 0x5C) {
        return false;
    }
    let clean_mods = modifiers & (MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN);
    target.vk == vk && target.modifiers == clean_mods
}

#[cfg(windows)]
pub fn current_mods() -> u32 {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
    let mut m = 0u32;
    unsafe {
        if GetKeyState(0x11) < 0 {
            m |= MOD_CONTROL;
        }
        if GetKeyState(0x12) < 0 {
            m |= MOD_ALT;
        }
        if GetKeyState(0x10) < 0 {
            m |= MOD_SHIFT;
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_and_format() {
        let c = parse_hotkey("Ctrl+Shift+A").unwrap();
        assert_eq!(c.modifiers, MOD_CONTROL | MOD_SHIFT);
        assert_eq!(c.vk, b'A' as u32);
        assert_eq!(format_hotkey(c), "Ctrl+Shift+A");

        assert!(matches_hotkey(0x0D, 0, "Return"));
        assert!(matches_hotkey(0x0D, 0, "Enter"));
        assert!(matches_hotkey(0x1B, 0, "Esc"));
        assert!(matches_hotkey(0x70, 0, "F1"));
        assert!(!matches_hotkey(0x70, MOD_CONTROL, "F1"));
        assert!(matches_hotkey(b'O' as u32, MOD_CONTROL, "Ctrl+O"));
        assert_eq!(parse_hotkey("Ctrl+A+B"), None);
        let key_hex = parse_hotkey("Ctrl+Key(0xdb)").unwrap();
        assert_eq!(format_hotkey(key_hex), "Ctrl+Key(0xdb)");
        assert!(parse_hotkey("Ctrl+Plus").is_some());
    }
}
