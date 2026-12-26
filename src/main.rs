#![cfg_attr(not(test), windows_subsystem = "windows")]

#[macro_use]
pub mod core;
pub mod daemon;
pub mod native_ui;
pub mod slint_ui;

slint::include_modules!();

fn main() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::HiDpi::{
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let args: Vec<String> = std::env::args().collect();
    let has_silent_arg = args
        .iter()
        .skip(1)
        .any(|a| a.eq_ignore_ascii_case("--silent") || a.eq_ignore_ascii_case("-s"));
    let smoke_test = args.iter().any(|a| a == "--smoke-test");

    let instance_name = args
        .windows(2)
        .find(|pair| pair[0] == "--instance-name")
        .map(|pair| pair[1].clone())
        .unwrap_or_else(|| core::ipc::DEFAULT_INSTANCE_NAME.to_string());

    let ui_mode = args
        .windows(2)
        .find(|pair| pair[0] == "--ui")
        .map(|pair| pair[1].clone());

    let exit_code = match ui_mode.as_deref() {
        Some("settings") => slint_ui::settings::run(&args, &instance_name, None, smoke_test),
        Some("plugins") => slint_ui::settings::run(&args, &instance_name, Some(2), smoke_test),
        Some("ocr") => slint_ui::ocr::run(&args, &instance_name, smoke_test),
        Some("formula") => slint_ui::formula::run(&args, &instance_name, smoke_test),
        Some("update") => slint_ui::update::run(&args, &instance_name, smoke_test),
        Some("about") => slint_ui::about::run(smoke_test),
        _ => {
            #[cfg(windows)]
            {
                daemon::run_daemon(instance_name, has_silent_arg)
            }
            #[cfg(not(windows))]
            {
                let _ = (instance_name, has_silent_arg);
                0
            }
        }
    };

    std::process::exit(exit_code);
}
