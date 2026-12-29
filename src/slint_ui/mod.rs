pub mod about;
pub mod formula;
pub mod ocr;
pub mod plugins;
pub mod settings;
pub mod update;

use slint::{ComponentHandle, SharedString};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use crate::core::paths::TempFileGuard;

#[cfg(windows)]
pub fn apply_window_theme<T: ComponentHandle>(win: &T, dark: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    if let Ok(wh) = win.window().window_handle().window_handle() {
        if let RawWindowHandle::Win32(h) = wh.as_raw() {
            crate::core::theme::apply_dark_titlebar(HWND(h.hwnd.get() as _), dark);
        }
    }
}

#[cfg(not(windows))]
pub fn apply_window_theme<T: ComponentHandle>(_win: &T, _dark: bool) {}

pub fn cli_theme_override(default_dark: bool) -> bool {
    let args: Vec<String> = std::env::args().collect();
    match arg_value(&args, "--theme").as_deref() {
        Some("dark") => true,
        Some("light") => false,
        _ => default_dark,
    }
}

pub fn cli_tab_override() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    arg_value(&args, "--tab").and_then(|s| s.parse::<i32>().ok())
}

pub fn cli_screenshot_path() -> Option<PathBuf> {
    let args: Vec<String> = std::env::args().collect();
    arg_value(&args, "--screenshot").map(PathBuf::from)
}

pub fn run_window<T: ComponentHandle + 'static>(win: &T, dark: bool, smoke_test: bool) -> i32 {
    if win.show().is_err() {
        return 1;
    }
    apply_window_theme(win, dark);
    if let Some(shot_path) = cli_screenshot_path() {
        let weak = win.as_weak();
        let timer = slint::Timer::default();
        let code_cell = std::rc::Rc::new(std::cell::Cell::new(0i32));
        let cc = code_cell.clone();
        timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(240),
            move || {
                if let Some(w) = weak.upgrade() {
                    match w.window().take_snapshot() {
                        Ok(buf) => {
                            if let Some(parent) = shot_path.parent() {
                                if !parent.as_os_str().is_empty() {
                                    let _ = std::fs::create_dir_all(parent);
                                }
                            }
                            if image::save_buffer(
                                &shot_path,
                                buf.as_bytes(),
                                buf.width(),
                                buf.height(),
                                image::ColorType::Rgba8,
                            )
                            .is_err()
                            {
                                cc.set(2);
                            }
                        }
                        Err(_) => {
                            cc.set(3);
                        }
                    }
                    let _ = w.hide();
                } else {
                    cc.set(1);
                }
                let _ = slint::quit_event_loop();
            },
        );
        let _ = slint::run_event_loop();
        return code_cell.get();
    }
    if smoke_test {
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(120),
            || {
                let _ = slint::quit_event_loop();
            },
        );
        let _ = slint::run_event_loop();
        let _ = win.hide();
        return 0;
    }
    let _ = win.run();
    0
}

fn copy_handler<T: ComponentHandle + 'static>(
    win: &T,
    label: SharedString,
    set_label: fn(&T, SharedString),
    copy: fn(&str) -> bool,
) -> impl Fn(SharedString) + 'static {
    let weak = win.as_weak();
    let timer = slint::Timer::default();
    move |text: SharedString| {
        let Some(w) = weak.upgrade() else { return };
        let copied = !text.trim().is_empty() && copy(&text);
        set_label(&w, if copied { "已复制" } else { "复制失败" }.into());
        let reset = weak.clone();
        let label = label.clone();
        timer.start(slint::TimerMode::SingleShot, Duration::from_millis(1400), move || {
            if let Some(w) = reset.upgrade() {
                set_label(&w, label.clone());
            }
        });
    }
}

pub fn rgba_to_slint_image(rgba: &[u8], width: u32, height: u32) -> slint::Image {
    if width == 0 || height == 0 || rgba.is_empty() {
        return slint::Image::default();
    }
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(width, height);
    let dst = buf.make_mut_bytes();
    let n = dst.len().min(rgba.len());
    dst[..n].copy_from_slice(&rgba[..n]);
    slint::Image::from_rgba8(buf)
}

pub fn open_url_in_browser(url: &str) {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return;
    }
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let wide: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = ShellExecuteW(
                None,
                PCWSTR(op.as_ptr()),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = trimmed;
    }
}

pub fn open_dir_in_explorer(dir: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer.exe")
            .arg(dir)
            .creation_flags(0x0800_0000)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
    }
}

pub fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_temp_file_guard_removes_on_drop() {
        let p = std::env::temp_dir().join(format!("scrshot_guard_test_{}.tmp", std::process::id()));
        let _ = std::fs::write(&p, b"test");
        assert!(p.exists());
        {
            let _g = TempFileGuard::new(Some(p.clone()));
        }
        assert!(!p.exists());
    }

    #[test]
    fn test_rgba_to_slint_image_zero_size() {
        let img = rgba_to_slint_image(&[], 0, 0);
        assert_eq!(img.size().width, 0);
        assert_eq!(img.size().height, 0);
    }
}
