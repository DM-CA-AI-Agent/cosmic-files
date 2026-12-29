// SPDX-License-Identifier: GPL-3.0-only

//! The file manager's translations.

use cosmic_files::localize::{message, message_with};
use gpui::SharedString;

/// The translation of `id`, or `id` itself so a missing string is visible.
pub fn text(id: &str) -> SharedString {
    message(id).unwrap_or_else(|| id.to_owned()).into()
}

pub fn text_with(id: &str, name: &str, value: &str) -> SharedString {
    message_with(id, name, value)
        .unwrap_or_else(|| id.to_owned())
        .into()
}

/// A menu label without the dots that say a dialog follows.
pub fn label(id: &str) -> SharedString {
    text(id)
        .trim_end_matches(['.', '\u{2026}'])
        .to_owned()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_label_has_a_translation() {
        let sources = [
            include_str!("window.rs"),
            include_str!("dialog.rs"),
            include_str!("rules.rs"),
            include_str!("drives.rs"),
        ];
        // Every literal handed to the functions above, so a new one cannot be missed.
        let ids = sources.iter().flat_map(|source| {
            ["text(\"", "text_with(\"", "label(\"", "Some(\""]
                .iter()
                .flat_map(move |call| source.split(call).skip(1))
                .filter_map(|rest| rest.split('"').next())
        });
        let mut checked = 0;
        for id in ids {
            assert!(message(id).is_some(), "{id}");
            checked += 1;
        }
        assert!(checked > 20, "found only {checked}");
    }
}
