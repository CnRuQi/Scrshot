use crate::core::config::{AppConfig, APP_VERSION};
use crate::core::theme::is_dark_mode;
use crate::native_ui::svg_render::app_icon_rgba;
use crate::slint_ui::{cli_theme_override, rgba_to_slint_image, run_window};
use crate::{AboutWindow, Theme};
use slint::ComponentHandle;

pub fn run(smoke_test: bool) -> i32 {
    let dark = cli_theme_override(is_dark_mode(AppConfig::load().theme_mode));
    let Ok(win) = AboutWindow::new() else {
        return 1;
    };
    win.global::<Theme>().invoke_sync_palette(dark);
    win.global::<Theme>()
        .set_reduce_motion(crate::core::theme::detect_reduce_motion());
    win.set_app_version(APP_VERSION.into());
    let icon_rgba = app_icon_rgba(96);
    win.set_app_icon(rgba_to_slint_image(&icon_rgba, 96, 96));

    let weak = win.as_weak();
    win.on_ok_clicked(move || {
        if let Some(w) = weak.upgrade() {
            let _ = w.hide();
        }
        let _ = slint::quit_event_loop();
    });

    run_window(&win, dark, smoke_test)
}
