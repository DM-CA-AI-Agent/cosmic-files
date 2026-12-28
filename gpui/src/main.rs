// SPDX-License-Identifier: GPL-3.0-only

//! `cosmic-files-gpui [folder...]` opens a window for each; `--trash` and
//! `--recents` open those views, and `--desktop` draws the desktop icons.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use cosmic_files_gpui::Location;
use cosmic_gpui::CosmicTheme;
use gpui::{App, QuitMode};

/// The place an argument names: a path, a `file:` address, or one of the views.
fn location(argument: &OsString) -> Option<Location> {
    let text = argument.to_str();
    let path = match text {
        Some("--trash") => return Some(Location::Trash),
        Some("--recents") => return Some(Location::Recents),
        Some(text) if text.starts_with("--") => {
            log::warn!("ignored argument {text:?}");
            return None;
        }
        Some(text) => match url::Url::parse(text) {
            Ok(url) if url.scheme() == "trash" => return Some(Location::Trash),
            Ok(url) if url.scheme() == "file" => match url.to_file_path() {
                Ok(path) => path,
                Err(()) => {
                    log::warn!("cannot open {text:?}");
                    return None;
                }
            },
            // A name with a colon in it parses as an address too.
            Ok(url) if url.has_authority() && !Path::new(text).exists() => {
                log::warn!("cannot open {text:?}: only local files are supported");
                return None;
            }
            _ => PathBuf::from(text),
        },
        None => PathBuf::from(argument),
    };
    Some(Location::Path(std::path::absolute(&path).unwrap_or(path)))
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let desktop = arguments.iter().any(|argument| argument == "--desktop");
    let mut places: Vec<Location> = arguments
        .iter()
        .filter(|argument| *argument != "--desktop" && *argument != "--no-daemon")
        .filter_map(location)
        .collect();
    if places.is_empty() {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        places.push(Location::Path(home));
    }

    // The desktop outlives its windows: displays come and go.
    let quit = if desktop {
        QuitMode::Explicit
    } else {
        QuitMode::LastWindowClosed
    };
    gpui_platform::application()
        .with_quit_mode(quit)
        .run(move |cx: &mut App| {
            CosmicTheme::set_mode(cosmic_files_gpui::theme_mode(), cx);
            CosmicTheme::follow_changes(cx);
            cosmic_files_gpui::init(cx);
            if desktop {
                cosmic_files_gpui::open_desktop(cx);
            } else {
                for place in places {
                    cosmic_files_gpui::open_window(place, cx);
                }
                cx.activate(true);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_name_folders_and_views() {
        let at = |text: &str| location(&OsString::from(text));
        let folder = |path: &str| Some(Location::Path(PathBuf::from(path)));
        assert_eq!(at("/tmp/a b"), folder("/tmp/a b"));
        assert_eq!(at("file:///tmp/a%20b"), folder("/tmp/a b"));
        assert_eq!(at("trash:///"), Some(Location::Trash));
        assert_eq!(at("--trash"), Some(Location::Trash));
        assert_eq!(at("--recents"), Some(Location::Recents));
        assert_eq!(at("sftp://host/x"), None);
        assert_eq!(at("--unknown"), None);
    }
}
