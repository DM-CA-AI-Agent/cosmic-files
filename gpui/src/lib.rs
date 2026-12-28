// SPDX-License-Identifier: GPL-3.0-only

//! COSMIC Files on GPUI: the file manager's window, and the file chooser other apps open.

mod browser;
pub mod chooser;
mod desktop;
mod dialog;
mod dnd;
mod drives;
mod grid;
mod launch;
mod ops;
mod places;
mod properties;
mod rules;
mod scan;
mod search;
mod settings;
mod tabs;
mod text;
mod thumbs;
mod watch;
mod window;

pub use cosmic_files::{
    dialog::{DialogChoice, DialogChoiceOption, DialogFilter, DialogFilterPattern, DialogKind},
    location::Location,
};
pub use desktop::open_desktop;
pub use window::Files;

/// Loads the translations and binds the keys. Call once before opening a window.
pub use settings::theme_mode;

pub fn init(cx: &mut gpui::App) {
    cosmic_files::localize::localize();
    cosmic_files::register_image_decoders();
    window::bind_keys(cx);
    dialog::bind_keys(cx);
}

pub(crate) const APP_ID: &str = "com.system76.CosmicFiles";

/// Opens a file window on `location`.
pub fn open_window(location: Location, cx: &mut gpui::App) {
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(
            None,
            gpui::size(gpui::px(1024.0), gpui::px(768.0)),
            cx,
        ))),
        window_min_size: Some(gpui::size(gpui::px(480.0), gpui::px(240.0))),
        app_id: Some(APP_ID.into()),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        gpui::AppContext::new(cx, |cx| Files::new(location, window, cx))
    });
    cx.spawn(async move |cx| {
        if let Err(error) = opened.await {
            log::error!("failed to open the window: {error:#}");
            // Without a window there is nothing to close, so quit instead of lingering.
            cx.update(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            });
        }
    })
    .detach();
}
