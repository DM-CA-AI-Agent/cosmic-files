// SPDX-License-Identifier: GPL-3.0-only

mod browser;
mod dialog;
mod ops;
mod rules;
mod scan;
mod text;
mod window;

use std::path::PathBuf;

use cosmic_files::location::Location;
use cosmic_gpui::{CosmicTheme, Mode};
use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

const APP_ID: &str = "com.system76.CosmicFiles";

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    cosmic_files::localize::localize();

    let start = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .map(|path| std::path::absolute(&path).unwrap_or(path))
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("/"));

    gpui_platform::application().run(move |cx: &mut App| {
        CosmicTheme::set_mode(Mode::System, cx);
        CosmicTheme::follow_changes(cx);
        window::bind_keys(cx);
        dialog::bind_keys(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1024.0), px(768.0)),
                cx,
            ))),
            window_min_size: Some(size(px(480.0), px(240.0))),
            app_id: Some(APP_ID.into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            cx.new(|cx| window::Files::new(Location::Path(start), window, cx))
        });
        // Without a window there is nothing to close, so quit instead of lingering.
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                log::error!("failed to open the window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}
