// SPDX-License-Identifier: GPL-3.0-only

//! COSMIC Files on GPUI: the file manager's window, and the file chooser other apps open.

mod browser;
pub mod chooser;
mod dialog;
mod grid;
mod ops;
mod places;
mod properties;
mod rules;
mod scan;
mod search;
mod text;
mod thumbs;
mod watch;
mod window;

pub use cosmic_files::{
    dialog::{DialogChoice, DialogChoiceOption, DialogFilter, DialogFilterPattern, DialogKind},
    location::Location,
};
pub use window::Files;

/// Loads the translations and binds the keys. Call once before opening a window.
pub fn init(cx: &mut gpui::App) {
    cosmic_files::localize::localize();
    window::bind_keys(cx);
    dialog::bind_keys(cx);
}
