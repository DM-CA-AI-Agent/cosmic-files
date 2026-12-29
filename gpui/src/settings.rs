// SPDX-License-Identifier: GPL-3.0-only

//! The settings panel, on the same settings upstream COSMIC Files keeps.

use cosmic_files::config::{AppTheme, Config, TypeToSearch};
use cosmic_gpui::{CosmicTheme, Mode, caption, heading, icon_button, rgba, scroll, switch};
use gpui::{AnyElement, Context, Div, IntoElement, Window, div, prelude::*, px};

use crate::{text::text, window::Files};

pub(crate) const WIDTH: f32 = 280.0;

const THEMES: [(AppTheme, &str); 3] = [
    (AppTheme::System, "match-desktop"),
    (AppTheme::Dark, "dark"),
    (AppTheme::Light, "light"),
];

const TYPING: [(TypeToSearch, &str); 3] = [
    (TypeToSearch::Recursive, "type-to-search-recursive"),
    (TypeToSearch::EnterPath, "type-to-search-enter-path"),
    (TypeToSearch::SelectByPrefix, "type-to-search-select"),
];

fn mode(theme: AppTheme) -> Mode {
    match theme {
        AppTheme::System => Mode::System,
        AppTheme::Dark => Mode::Dark,
        AppTheme::Light => Mode::Light,
    }
}

/// The lightness the settings ask for.
pub fn theme_mode() -> Mode {
    mode(Config::load().1.app_theme)
}

/// One of a few things to choose, saved with `set`. The names can be long, so
/// each has a line of its own, which wraps.
fn choice<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &'static [(T, &'static str)],
    current: T,
    set: fn(&mut Config, T),
    cx: &mut Context<Files>,
) -> Div {
    let theme = CosmicTheme::get(cx);
    let chosen = rgba(theme.accent.base);
    let hover = rgba(theme.primary(false).component.hover);
    div()
        .flex()
        .flex_col()
        .children(options.iter().enumerate().map(|(index, &(value, key))| {
            div()
                .id((id, index))
                .flex()
                .gap(px(8.0))
                .p(px(4.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(
                    div()
                        .w(px(16.0))
                        .flex_shrink_0()
                        .text_color(chosen)
                        .when(value == current, |mark| mark.child("\u{2713}")),
                )
                .child(div().flex_1().min_w_0().child(text(key)))
                .on_click(cx.listener(move |files, _, window, cx| {
                    files.change(|config| set(config, value), window, cx);
                }))
        }))
}

impl Files {
    /// Saves a change made in the panel and puts it into effect.
    fn change(
        &mut self,
        change: impl FnOnce(&mut Config),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.config.app_theme;
        self.config = Config::update(change);
        if self.config.app_theme != theme {
            CosmicTheme::set_mode(mode(self.config.app_theme), cx);
        }
        // Typing goes on in the list, not in the control just used.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_choosing() {
            return;
        }
        self.settings_open = !self.settings_open;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn settings_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings_open {
            return None;
        }
        let border = rgba(CosmicTheme::get(cx).primary(false).divider);
        let toggle = |id: &'static str, on: bool, set: fn(&mut Config), cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(text(id))
                .child(
                    switch(id, on, cx).on_click(cx.listener(move |files, _, window, cx| {
                        files.change(set, window, cx);
                    })),
                )
        };
        let rows = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(caption(text("appearance")))
            .child(choice(
                "theme",
                &THEMES,
                self.config.app_theme,
                |config, value| config.app_theme = value,
                cx,
            ))
            .child(caption(text("type-to-search")))
            .child(choice(
                "type-to-search",
                &TYPING,
                self.config.type_to_search,
                |config, value| config.type_to_search = value,
                cx,
            ))
            .child(caption(text("other")))
            .child(toggle(
                "single-click",
                self.config.tab.single_click,
                |config| config.tab.single_click = !config.tab.single_click,
                cx,
            ))
            .child(toggle(
                "show-recents",
                self.config.show_recents,
                |config| config.show_recents = !config.show_recents,
                cx,
            ));
        Some(
            div()
                .flex()
                .flex_col()
                .w(px(WIDTH))
                .flex_shrink_0()
                .p(px(8.0))
                .gap(px(8.0))
                .border_l_1()
                .border_color(border)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(heading(text("settings")))
                        .child(
                            icon_button("close-settings", "window-close-symbolic", "\u{2715}", cx)
                                .on_click(cx.listener(|files, _, window, cx| {
                                    files.toggle_settings(window, cx);
                                })),
                        ),
                )
                .child(scroll("settings", rows).flex_1())
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_is_named() {
        let keys = THEMES
            .map(|(_, key)| key)
            .into_iter()
            .chain(TYPING.map(|(_, key)| key))
            .chain([
                "settings",
                "appearance",
                "type-to-search",
                "other",
                "single-click",
                "show-recents",
            ]);
        for key in keys {
            assert!(cosmic_files::localize::message(key).is_some(), "{key}");
        }
    }
}
