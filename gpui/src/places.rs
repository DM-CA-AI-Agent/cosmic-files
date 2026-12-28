// SPDX-License-Identifier: GPL-3.0-only

//! The sidebar, from the same favorites the libcosmic app keeps.

use std::path::{Path, PathBuf};

use cosmic_files::{
    config::{Config, Favorite},
    location::Location,
};

use crate::text::text;

pub struct Place {
    pub label: gpui::SharedString,
    pub location: Location,
}

/// Recents, the favorites that lead somewhere, and the trash.
pub fn places(config: &Config) -> Vec<Place> {
    let mut places = Vec::new();
    if config.show_recents {
        places.push(Place {
            label: text("recents"),
            location: Location::Recents,
        });
    }
    let home = dirs::home_dir();
    for favorite in &config.favorites {
        // Network favorites need mounting first, which is not here yet.
        if matches!(favorite, Favorite::Network { .. }) {
            continue;
        }
        let Some(path) = favorite.path_opt() else {
            continue;
        };
        // An unset XDG directory is reported as the home folder itself.
        if *favorite != Favorite::Home && Some(&path) == home.as_ref() {
            continue;
        }
        if let Some(label) = favorite.display_name() {
            places.push(Place {
                label: label.into(),
                location: Location::Path(path),
            });
        }
    }
    places.push(Place {
        label: text("trash"),
        location: Location::Trash,
    });
    places
}

pub fn is_favorite(config: &Config, path: &Path) -> bool {
    config
        .favorites
        .iter()
        .any(|favorite| favorite.path_opt().as_deref() == Some(path))
}

/// Adds `path` to the sidebar, or takes it out if it is there.
pub fn toggle_favorite(favorites: &mut Vec<Favorite>, path: PathBuf) {
    let before = favorites.len();
    favorites.retain(|favorite| favorite.path_opt().as_ref() != Some(&path));
    if favorites.len() == before {
        favorites.push(Favorite::from_path(path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggling_twice_leaves_the_sidebar_as_it_was() {
        let mut favorites = vec![Favorite::Home];
        toggle_favorite(&mut favorites, "/srv".into());
        assert_eq!(favorites, [Favorite::Home, Favorite::Path("/srv".into())]);
        toggle_favorite(&mut favorites, "/srv".into());
        assert_eq!(favorites, [Favorite::Home]);
    }
}
