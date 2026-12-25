// No console window for release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod buffer;
mod config;
mod document;
mod ex;
mod print;
mod spell;
mod theme;
mod vim;
mod wsl;

use std::path::PathBuf;

use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};

fn main() {
    let file = std::env::args_os().nth(1).map(PathBuf::from);

    gpui_platform::application().run(move |cx: &mut App| {
        let config = config::Config::load();
        let bounds = Bounds::centered(
            None,
            size(px(config.window_width), px(config.window_height)),
            cx,
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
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
