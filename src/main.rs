// No console window for release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod buffer;
mod config;
mod document;
mod ex;
mod print;
mod spell;
mod syntax;
mod theme;
mod vim;
mod wsl;

use std::path::PathBuf;

use gpui::{
    App, AppContext, Bounds, Pixels, Size, TitlebarOptions, WindowBounds, WindowOptions, point, px,
    size,
};

/// Fit the initial client window comfortably inside the primary display's usable work area,
/// reserving room for the Windows titlebar/frame and taskbar across DPI scales.
fn fitted_window_bounds(
    preferred_w: f32,
    preferred_h: f32,
    min_w: f32,
    min_h: f32,
    cx: &App,
) -> (Bounds<Pixels>, Size<Pixels>) {
    let Some(display) = cx.primary_display() else {
        let w = preferred_w.max(min_w);
        let h = preferred_h.max(min_h);
        return (
            Bounds::centered(None, size(px(w), px(h)), cx),
            size(px(min_w), px(min_h)),
        );
    };
    let visible = display.visible_bounds();
    let vw = f32::from(visible.size.width);
    let vh = f32::from(visible.size.height);
    let max_w = (vw - 48.0).min(vw * 0.88).max(360.0);
    let max_h = (vh - 96.0).min(vh * 0.84).max(280.0);
    let eff_min_w = min_w.min(max_w);
    let eff_min_h = min_h.min(max_h);
    let w = preferred_w.clamp(eff_min_w, max_w);
    let h = preferred_h.clamp(eff_min_h, max_h);
    let x = f32::from(visible.origin.x) + ((vw - w) * 0.5).max(16.0);
    let y = f32::from(visible.origin.y) + ((vh - h) * 0.5).max(40.0);
    (
        Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
        size(px(eff_min_w), px(eff_min_h)),
    )
}

fn main() {
    let file = std::env::args_os().nth(1).map(PathBuf::from);

    gpui_platform::application().run(move |cx: &mut App| {
        let config = config::Config::load();
        let (bounds, min_size) =
            fitted_window_bounds(config.window_width, config.window_height, 480.0, 360.0, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(min_size),
            titlebar: Some(TitlebarOptions {
                title: Some("Mencatat".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| app::Mencatat::new(config, file, window, cx));
            let handle = view.clone();
            window.on_window_should_close(cx, move |window, cx| {
                handle.update(cx, |this, cx| this.on_close_request(window, cx))
            });
            window.activate_window();
            view
        })
        .detach();

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
