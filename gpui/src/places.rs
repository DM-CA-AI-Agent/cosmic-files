// SPDX-License-Identifier: GPL-3.0-only

//! The sidebar, from the same favorites upstream COSMIC Files keeps.

use std::path::{Path, PathBuf};

use cosmic_files::{
    config::{Config, Favorite},
    location::Location,
};

use crate::text::text;

#[derive(Clone)]
pub struct Place {
    pub label: gpui::SharedString,
    pub location: Location,
    /// Its position among the configured favorites; `None` for a built-in entry.
    pub favorite: Option<usize>,
}

impl Place {
    fn built_in(label: &str, location: Location) -> Self {
        Self {
            label: text(label),
            location,
            favorite: None,
        }
    }
}

/// Recents, the favorites that lead somewhere, the trash and, if `network` can be
/// browsed, the list of servers.
pub fn places(config: &Config, network: bool) -> Vec<Place> {
    let mut places = Vec::new();
    if config.show_recents {
        places.push(Place::built_in("recents", Location::Recents));
    }
    let home = dirs::home_dir();
    for (index, favorite) in config.favorites.iter().enumerate() {
        let Some(path) = favorite.path_opt() else {
            continue;
        };
        // An unset XDG directory is reported as the home folder itself.
        if *favorite != Favorite::Home && Some(&path) == home.as_ref() {
            continue;
        }
        let Some(label) = favorite.display_name() else {
            continue;
        };
        // Scanning a network location mounts it first, when it has to.
        let location = match favorite {
            Favorite::Network { uri, name, .. } => {
                Location::Network(uri.clone(), name.clone(), Some(path))
            }
            _ => Location::Path(path),
        };
        places.push(Place {
            label: label.into(),
            location,
            favorite: Some(index),
        });
    }
    places.push(Place::built_in("trash", Location::Trash));
    if network {
        let root = Location::Network("network:///".to_owned(), text("networks").to_string(), None);
        places.push(Place::built_in("networks", root));
    }
    places
}

pub fn is_favorite(config: &Config, path: &Path) -> bool {
    config
        .favorites
        .iter()
        .any(|favorite| favorite.path_opt().as_deref() == Some(path))
}

/// Adds `folder` to the sidebar, or takes it out if it is there. `server` is the URI
/// and name of a folder on the network, which is how it gets mounted again.
pub fn toggle_favorite(
    favorites: &mut Vec<Favorite>,
    folder: PathBuf,
    server: Option<(String, String)>,
) {
    let before = favorites.len();
    favorites.retain(|favorite| favorite.path_opt().as_ref() != Some(&folder));
    if favorites.len() == before {
        favorites.push(match server {
            Some((uri, name)) => Favorite::Network {
                uri,
                name,
                path: folder,
            },
            None => Favorite::from_path(folder),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggling_twice_leaves_the_sidebar_as_it_was() {
        let mut favorites = vec![Favorite::Home];
        toggle_favorite(&mut favorites, "/srv".into(), None);
        assert_eq!(favorites, [Favorite::Home, Favorite::Path("/srv".into())]);
        toggle_favorite(&mut favorites, "/srv".into(), None);
        assert_eq!(favorites, [Favorite::Home]);
    }

    #[test]
    fn a_network_favorite_opens_its_server() {
        let mut config = Config {
            favorites: Vec::new(),
            show_recents: false,
            ..Config::default()
        };
        toggle_favorite(
            &mut config.favorites,
            "/run/share".into(),
            Some(("smb://host/share".into(), "share".into())),
        );
        let places = places(&config, false);
        assert_eq!(places[0].favorite, Some(0));
        assert!(matches!(
            &places[0].location,
            Location::Network(uri, name, Some(path))
                if uri == "smb://host/share" && name == "share" && path.ends_with("share")
        ));
    }
}
