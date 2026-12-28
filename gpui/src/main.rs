// SPDX-License-Identifier: GPL-3.0-only

//! `cosmic-files-gpui [folder]` opens a window; `--desktop` draws the desktop icons.

use std::path::PathBuf;

use cosmic_files_gpui::Location;
use cosmic_gpui::{CosmicTheme, Mode};
use gpui::{App, QuitMode};

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let argument = std::env::args_os().nth(1);
    let desktop = argument.as_deref() == Some("--desktop".as_ref());
    let start = argument
        .filter(|_| !desktop)
        .map(PathBuf::from)
        .map(|path| std::path::absolute(&path).unwrap_or(path))
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("/"));

    // The desktop outlives its windows: displays come and go.
    let quit = if desktop {
        QuitMode::Explicit
    } else {
        QuitMode::LastWindowClosed
    };
    gpui_platform::application()
        .with_quit_mode(quit)
        .run(move |cx: &mut App| {
            CosmicTheme::set_mode(Mode::System, cx);
            CosmicTheme::follow_changes(cx);
            cosmic_files_gpui::init(cx);
            if desktop {
                cosmic_files_gpui::open_desktop(cx);
            } else {
                cosmic_files_gpui::open_window(Location::Path(start), cx);
                cx.activate(true);
            }
        });
}
