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

pub fn compute_centered_adaptive_rect(
    work: (i32, i32, i32, i32),
    desired_outer: (i32, i32),
    min_outer: (i32, i32),
) -> (i32, i32, i32, i32) {
    let (work_left, work_top, work_right, work_bottom) = work;
    let work_w = work_right.saturating_sub(work_left).max(1);
    let work_h = work_bottom.saturating_sub(work_top).max(1);
    let max_w = (((work_w as i64) * 92) / 100).clamp(1, i32::MAX as i64) as i32;
    let max_h = (((work_h as i64) * 92) / 100).clamp(1, i32::MAX as i64) as i32;
    let min_w = min_outer.0.max(1).min(max_w);
    let min_h = min_outer.1.max(1).min(max_h);
    let w = desired_outer.0.clamp(min_w, max_w);
    let h = desired_outer.1.clamp(min_h, max_h);
    let x = (work_left + (work_w - w) / 2)
        .clamp(work_left, work_right.saturating_sub(w).max(work_left));
    let y =
        (work_top + (work_h - h) / 2).clamp(work_top, work_bottom.saturating_sub(h).max(work_top));
    (x, y, w, h)
}

#[cfg(windows)]
fn try_fit_and_center_window<T: ComponentHandle>(win: &T) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetCursorPos, GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER,
    };

    let win_handle = win.window().window_handle();
    let Ok(wh) = win_handle.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(h) = wh.as_raw() else {
        return false;
    };
    let hwnd = HWND(h.hwnd.get() as _);

    unsafe {
        let mut cursor = POINT::default();
        let monitor = if GetCursorPos(&mut cursor).is_ok() {
            MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
        };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut mi).as_bool() {
            return false;
        }

        let mut win_rect = RECT::default();
        if GetWindowRect(hwnd, &mut win_rect).is_err() {
            return false;
        }
        let cur_w = (win_rect.right - win_rect.left).max(1);
        let cur_h = (win_rect.bottom - win_rect.top).max(1);
        let mut client_rect = RECT::default();
        let (frame_w, frame_h) = if GetClientRect(hwnd, &mut client_rect).is_ok() {
            let cw = (client_rect.right - client_rect.left).max(0);
            let ch = (client_rect.bottom - client_rect.top).max(0);
            ((cur_w - cw).max(0), (cur_h - ch).max(0))
        } else {
            (0, 0)
        };

        let work = (
            mi.rcWork.left,
            mi.rcWork.top,
            mi.rcWork.right,
            mi.rcWork.bottom,
        );
        let (x, y, w, h) =
            compute_centered_adaptive_rect(work, (cur_w, cur_h), (frame_w + 1, frame_h + 1));

        if w != cur_w || h != cur_h {
            win.window().set_size(slint::PhysicalSize::new(
                (w - frame_w).max(1) as u32,
                (h - frame_h).max(1) as u32,
            ));
        }
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    true
}

#[cfg(windows)]
pub fn fit_and_center_window<T: ComponentHandle>(win: &T) {
    let _ = try_fit_and_center_window(win);
}

#[cfg(not(windows))]
fn try_fit_and_center_window<T: ComponentHandle>(_win: &T) -> bool {
    true
}

#[cfg(not(windows))]
pub fn fit_and_center_window<T: ComponentHandle>(_win: &T) {}

fn schedule_fit_and_theme<T: ComponentHandle + 'static>(
    win: &T,
    dark: bool,
) -> Option<std::rc::Rc<slint::Timer>> {
    if try_fit_and_center_window(win) {
        apply_window_theme(win, dark);
        return None;
    }
    // Slint's winit backend creates the native HWND lazily after the event loop starts.
    let timer = std::rc::Rc::new(slint::Timer::default());
    let timer_weak = std::rc::Rc::downgrade(&timer);
    let win_weak = win.as_weak();
    let attempts = std::cell::Cell::new(0u8);
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(4),
        move || {
            let Some(w) = win_weak.upgrade() else {
                if let Some(t) = timer_weak.upgrade() {
                    t.stop();
                }
                return;
            };
            let settled = try_fit_and_center_window(&w);
            if settled {
                apply_window_theme(&w, dark);
            }
            let next = attempts.get().saturating_add(1);
            attempts.set(next);
            if settled || next >= 100 {
                if let Some(t) = timer_weak.upgrade() {
                    t.stop();
                }
            }
        },
    );
    Some(timer)
}

pub fn run_window<T: ComponentHandle + 'static>(win: &T, dark: bool, smoke_test: bool) -> i32 {
    if win.show().is_err() {
        return 1;
    }
    apply_window_theme(win, dark);
    let _fit_timer = schedule_fit_and_theme(win, dark);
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
        timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(1400),
            move || {
                if let Some(w) = reset.upgrade() {
                    set_label(&w, label.clone());
                }
            },
        );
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

    #[test]
    fn test_compute_centered_adaptive_rect_2560x1440() {
        let (x, y, w, h) =
            compute_centered_adaptive_rect((0, 0, 2560, 1440), (860, 760), (660, 500));
        assert_eq!((w, h), (860, 760));
        assert_eq!((x, y), (850, 340));
    }

    #[test]
    fn test_compute_centered_adaptive_rect_1080p_150pct_logical() {
        // 1920x1080@150% minus taskbar gives ~1280x680 logical work area; 92% cap is 1177x625.
        let (x, y, w, h) =
            compute_centered_adaptive_rect((0, 0, 1280, 680), (860, 760), (660, 500));
        assert_eq!((w, h), (860, 625));
        assert_eq!((x, y), (210, 27));
        assert!(x >= 0 && x + w <= 1280);
        assert!(y >= 0 && y + h <= 680);

        let (ox, oy, ow, oh) =
            compute_centered_adaptive_rect((0, 0, 1280, 680), (1240, 700), (720, 480));
        assert_eq!((ow, oh), (1177, 625));
        assert_eq!((ox, oy), (51, 27));
    }

    #[test]
    fn test_compute_centered_adaptive_rect_1366x768() {
        let (x, y, w, h) =
            compute_centered_adaptive_rect((0, 0, 1366, 768), (1040, 680), (720, 480));
        assert_eq!((w, h), (1040, 680));
        assert_eq!((x, y), (163, 44));

        let (sx, sy, sw, sh) =
            compute_centered_adaptive_rect((0, 0, 1366, 768), (860, 760), (660, 500));
        assert_eq!((sw, sh), (860, 706));
        assert_eq!((sx, sy), (253, 31));
    }

    #[test]
    fn test_compute_centered_adaptive_rect_negative_secondary_monitor() {
        let work = (-1920, 0, 0, 1040);
        let (x, y, w, h) = compute_centered_adaptive_rect(work, (960, 660), (700, 480));
        assert_eq!((w, h), (960, 660));
        assert_eq!((x, y), (-1440, 190));
        assert!(x >= work.0 && x + w <= work.2);
        assert!(y >= work.1 && y + h <= work.3);
    }

    #[test]
    fn test_compute_centered_adaptive_rect_clamps_min_to_work_cap() {
        // Tiny screen caps min_outer at 92% of work area.
        let (x, y, w, h) = compute_centered_adaptive_rect((0, 0, 500, 400), (800, 600), (660, 500));
        assert_eq!((w, h), (460, 368));
        assert_eq!((x, y), (20, 16));

        // Desired smaller than min_outer gets raised to min_outer.
        let (x2, y2, w2, h2) =
            compute_centered_adaptive_rect((0, 0, 1280, 680), (400, 300), (660, 500));
        assert_eq!((w2, h2), (660, 500));
        assert_eq!((x2, y2), (310, 90));
    }
}
