// SPDX-License-Identifier: GPL-3.0-only

//! The grid view: the same rows as the list, as tiles.

use cosmic_gpui::{CosmicTheme, radius, rgba};
use gpui::{
    AnyElement, Context, Div, Hsla, MouseButton, ObjectFit, Stateful, Window, div, img, prelude::*,
    px, uniform_list,
};

use crate::{dnd, window::Files};

pub const TILE_WIDTH: f32 = 120.0;
pub const TILE_HEIGHT: f32 = 128.0;
const PICTURE: f32 = 72.0;

/// How many tiles fit across `width`.
pub fn columns(width: f32) -> usize {
    (width / TILE_WIDTH).floor().max(1.0) as usize
}

impl Files {
    /// The tile for one row. `plate` goes behind the name, where it needs one.
    pub(crate) fn tile(
        &self,
        index: usize,
        plate: Option<Hsla>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = CosmicTheme::get(cx);
        let hover = rgba(theme.list_button.hover);
        let corner = radius(theme.radius_s());
        let (accent, on_accent) = (rgba(theme.accent_color()), rgba(theme.on_accent_color()));
        let row = &self.shown[index];
        let picture = self.pictures.get(row).or_else(|| row.icon.clone());
        let selected = self.browser.is_selected(index);
        let tile = div()
            .id(("tile", index))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.0))
            .p(px(4.0))
            .w(px(TILE_WIDTH))
            .h(px(TILE_HEIGHT))
            .overflow_hidden()
            .rounded(corner)
            .map(|tile| {
                if selected {
                    tile.bg(accent).text_color(on_accent)
                } else {
                    tile.hover(move |style| style.bg(hover))
                }
            })
            // The box holds its size whatever shape the picture is.
            .child(
                div()
                    .size(px(PICTURE))
                    .flex_none()
                    .overflow_hidden()
                    .children(
                        picture.map(|path| img(path).size_full().object_fit(ObjectFit::Contain)),
                    ),
            )
            .child(
                div()
                    .max_w_full()
                    .px(px(4.0))
                    .rounded(corner)
                    .when_some(plate.filter(|_| !selected), |name, plate| name.bg(plate))
                    .text_center()
                    .line_clamp(2)
                    .child(row.shown().to_owned()),
            )
            .on_click(
                cx.listener(move |files, event: &gpui::ClickEvent, window, cx| {
                    if event.click_count() == 2 {
                        files.activated(index, window, cx);
                    } else {
                        files.clicked(index, window, cx);
                    }
                }),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |files, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    files.browser.click_for_menu(index);
                    files.open_menu(event.position, window, cx);
                }),
            );
        if self.is_choosing() {
            tile
        } else {
            dnd::wire(tile, row, selected, &self.selection, &cx.weak_entity())
        }
    }

    /// Draws the lines that are on screen, `self.columns` tiles to a line.
    pub(crate) fn tiles(
        &self,
        lines: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let columns = self.columns;
        lines
            .map(|line| {
                let first = line * columns;
                let tiles: Vec<_> = (first..(first + columns).min(self.shown.len()))
                    .map(|index| self.tile(index, None, cx))
                    .collect();
                div().flex().children(tiles).into_any_element()
            })
            .collect()
    }

    pub(crate) fn grid(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        self.columns = columns(f32::from(window.viewport_size().width) - self.sidebar_width());
        let lines = self.shown.len().div_ceil(self.columns);
        uniform_list(
            "grid",
            lines,
            cx.processor(|files, range, _, cx| files.tiles(range, cx)),
        )
        .track_scroll(&self.scroll)
        .size_full()
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_narrower_than_a_tile_still_has_a_column() {
        assert_eq!(columns(50.0), 1);
        assert_eq!(columns(TILE_WIDTH * 3.5), 3);
    }
}
