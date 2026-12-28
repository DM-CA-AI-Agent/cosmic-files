// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use cosmic_files::{item::folder_name, localize::message, location::Location};
use cosmic_gpui::{
    Column, NavItem, Table, header_bar, icon_button, resize_edges, scroll, window_frame,
};
use gpui::{
    App, Context, FocusHandle, IntoElement, KeyBinding, Render, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, actions, div, prelude::*, px,
};

use crate::{
    browser::{Browser, MODIFIED, Row, SIZE},
    scan::scan,
};

actions!(
    files,
    [
        SelectNext,
        SelectPrevious,
        SelectFirst,
        SelectLast,
        Open,
        Parent,
        Back,
        Forward,
        Reload,
        ToggleHidden
    ]
);

const CONTEXT: &str = "Files";

pub fn bind_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("home", SelectFirst, context),
        KeyBinding::new("end", SelectLast, context),
        KeyBinding::new("enter", Open, context),
        KeyBinding::new("alt-up", Parent, context),
        KeyBinding::new("backspace", Parent, context),
        KeyBinding::new("alt-left", Back, context),
        KeyBinding::new("alt-right", Forward, context),
        KeyBinding::new("f5", Reload, context),
        KeyBinding::new("ctrl-h", ToggleHidden, context),
    ]);
}

/// The translation of `id`, or `id` itself so a missing string is visible.
fn text(id: &str) -> SharedString {
    message(id).unwrap_or_else(|| id.to_owned()).into()
}

/// The sidebar: a label and where it leads.
fn places() -> Vec<(SharedString, Location)> {
    let home = dirs::home_dir();
    let folders = [
        dirs::document_dir(),
        dirs::download_dir(),
        dirs::audio_dir(),
        dirs::picture_dir(),
        dirs::video_dir(),
    ]
    .into_iter()
    .flatten()
    // An unset XDG directory is reported as the home folder itself.
    .filter(|path| Some(path) != home.as_ref());
    let mut places = vec![Location::Recents];
    places.extend(home.iter().cloned().chain(folders).map(Location::Path));
    places.push(Location::Trash);
    places
        .into_iter()
        .map(|place| (title(&place), place))
        .collect()
}

fn title(location: &Location) -> SharedString {
    match location {
        Location::Recents => text("recents"),
        Location::Trash => text("trash"),
        Location::Path(path) if path.parent().is_none() => "/".into(),
        Location::Path(path) => folder_name(path).0.into(),
        other => other.to_string().into(),
    }
}

pub struct Files {
    browser: Browser,
    /// The rows as last arranged, shared with the table's callbacks.
    shown: Arc<[Row]>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    error: Option<SharedString>,
}

impl Files {
    pub fn new(location: Location, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut files = Self {
            browser: Browser::new(location),
            shown: Arc::from([]),
            focus,
            scroll: UniformListScrollHandle::new(),
            error: None,
        };
        files.load(window, cx);
        files
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.shown = (0..self.browser.len())
            .filter_map(|i| self.browser.row(i).cloned())
            .collect();
        cx.notify();
    }

    /// Scans the current location without holding up the window.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.browser.start_loading();
        let location = self.browser.location().clone();
        window.set_window_title(&title(&location));
        self.error = None;
        self.refresh(cx);
        cx.spawn(async move |this, cx| {
            let rows = cx
                .background_executor()
                .spawn(async move { scan(&location) })
                .await;
            // The window may have closed while we were reading.
            let _ = this.update(cx, |this, cx| {
                if this.browser.loaded(generation, rows) {
                    this.refresh(cx);
                }
            });
        })
        .detach();
    }

    fn go_to(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
        if self.browser.go_to(location) {
            self.load(window, cx);
        }
    }

    fn open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.browser.row(index) else {
            return;
        };
        let Some(path) = row.path.clone() else {
            return;
        };
        if row.is_dir {
            self.go_to(Location::Path(path), window, cx);
        } else if let Err(error) = open::that_detached(&path) {
            log::warn!("failed to open {}: {error}", path.display());
            self.error = Some(format!("{}: {error}", path.display()).into());
            cx.notify();
        }
    }

    fn move_selection(
        &mut self,
        to: impl FnOnce(&mut Browser) -> Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = to(&mut self.browser) {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn table(&self, cx: &mut Context<Self>) -> Table {
        let columns = vec![
            Column::icon("", 40.0),
            Column::fill(text("name")),
            Column {
                numeric: false,
                ..Column::number(text("modified"), 200.0)
            },
            Column::number(text("size"), 100.0),
        ];
        let cells = self.shown.clone();
        let icons = self.shown.clone();
        let this = cx.entity();
        let select = this.clone();
        let activate = this.clone();
        Table::new(
            "files",
            columns,
            self.shown.len(),
            self.browser.sort,
            move |row, column| {
                let Some(row) = cells.get(row) else {
                    return SharedString::default();
                };
                match column {
                    MODIFIED => row.modified_text.clone().into(),
                    SIZE => row.size_text.clone().into(),
                    _ => row.name.clone().into(),
                }
            },
        )
        .icon(move |row| icons.get(row).and_then(|row| row.icon.clone()))
        .selected(self.browser.selected())
        .track_scroll(&self.scroll)
        .on_select(move |row, _, cx| {
            select.update(cx, |files, cx| {
                files.browser.select(row);
                cx.notify();
            });
        })
        .on_activate(move |row, window, cx| {
            activate.update(cx, |files, cx| files.open(row, window, cx));
        })
        .on_sort(move |sort, _, cx| {
            this.update(cx, |files, cx| {
                // The icon column has nothing to sort by.
                if sort.column != 0 {
                    files.browser.set_sort(sort);
                    files.refresh(cx);
                }
            });
        })
    }
}

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let location = self.browser.location().clone();

        let navigation = div()
            .flex()
            .gap(px(4.0))
            .child(
                icon_button("back", "go-previous-symbolic", "←", cx)
                    .when(!self.browser.can_go_back(), |b| b.opacity(0.4))
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
            )
            .child(
                icon_button("forward", "go-next-symbolic", "→", cx)
                    .when(!self.browser.can_go_forward(), |b| b.opacity(0.4))
                    .on_click(cx.listener(|this, _, window, cx| this.forward(window, cx))),
            )
            .child(
                icon_button("parent", "go-up-symbolic", "↑", cx)
                    .when(self.browser.parent().is_none(), |b| b.opacity(0.4))
                    .on_click(cx.listener(|this, _, window, cx| this.parent(window, cx))),
            );
        let tools = div()
            .flex()
            .gap(px(4.0))
            .child(
                icon_button("hidden", "view-reveal-symbolic", ".*", cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.browser.toggle_hidden();
                        this.refresh(cx);
                    },
                )),
            )
            .child(
                icon_button("reload", "view-refresh-symbolic", "⟳", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
            );

        let mut sidebar = Vec::new();
        for (index, (label, place)) in places().into_iter().enumerate() {
            let item = NavItem::new(("place", index), label)
                .active(place == location)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.go_to(place.clone(), window, cx)),
                );
            sidebar.push(item);
        }

        let content = if !self.shown.is_empty() {
            self.table(cx).into_any_element()
        } else {
            div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(if self.browser.loading {
                    SharedString::from("…")
                } else {
                    text("empty-folder")
                })
                .into_any_element()
        };

        window_frame(cx)
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &SelectNext, _, cx| this.move_selection(|b| b.step(1), cx)),
            )
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| {
                this.move_selection(|b| b.step(-1), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| {
                this.move_selection(Browser::select_first, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| {
                this.move_selection(Browser::select_last, cx)
            }))
            .on_action(cx.listener(|this, _: &Open, window, cx| {
                if let Some(index) = this.browser.selected() {
                    this.open(index, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Parent, window, cx| this.parent(window, cx)))
            .on_action(cx.listener(|this, _: &Back, window, cx| this.back(window, cx)))
            .on_action(cx.listener(|this, _: &Forward, window, cx| this.forward(window, cx)))
            .on_action(cx.listener(|this, _: &Reload, window, cx| this.load(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleHidden, _, cx| {
                this.browser.toggle_hidden();
                this.refresh(cx);
            }))
            .child(header_bar(title(&location), navigation, tools, window, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .w(px(200.0))
                            .flex_shrink_0()
                            .p(px(8.0))
                            .child(scroll("places", div().flex().flex_col().children(sidebar))),
                    )
                    .child(div().flex_1().min_w_0().pr(px(8.0)).child(content)),
            )
            .children(
                self.error
                    .clone()
                    .map(|error| div().px(px(8.0)).child(error)),
            )
            .children(resize_edges(window))
    }
}

impl Files {
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browser.back() {
            self.load(window, cx);
        }
    }

    fn forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browser.forward() {
            self.load(window, cx);
        }
    }

    fn parent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.browser.parent() {
            self.go_to(parent, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_label_has_a_translation() {
        for id in [
            "recents",
            "trash",
            "name",
            "modified",
            "size",
            "empty-folder",
        ] {
            assert!(message(id).is_some(), "{id}");
        }
    }
}
