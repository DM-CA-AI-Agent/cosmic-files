// SPDX-License-Identifier: GPL-3.0-only

//! The desktop: the desktop folder's icons on a layer under the windows, one
//! surface per display. It is the same view as a file window, without the chrome.

use std::collections::HashMap;

use cosmic_files::{config::Config, location::Location};
use cosmic_gpui::{CosmicTheme, context_menu, rgba};
use gpui::{
    AnyElement, App, AppContext as _, Context, DisplayId, MouseButton, WindowBackgroundAppearance,
    WindowBounds, WindowHandle, WindowKind, WindowOptions, div,
    layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions},
    prelude::*,
    px,
};

use crate::{
    grid::TILE_HEIGHT,
    window::{CONTEXT, Files},
};

const PADDING: f32 = 8.0;

/// The surfaces that are up. `None` while one is still being opened.
#[derive(Default)]
struct Surfaces(HashMap<DisplayId, Option<WindowHandle<Files>>>);

impl gpui::Global for Surfaces {}

/// Puts icons on every display, now and as displays come and go.
/// The application must use `QuitMode::Explicit`: there are moments with no display.
pub fn open_desktop(cx: &mut App) {
    cx.set_global(Surfaces::default());
    sync(cx);
    cx.observe_displays(|_, cx| sync(cx)).detach();
}

fn sync(cx: &mut App) {
    let displays: Vec<DisplayId> = cx.displays().iter().map(|display| display.id()).collect();
    let surfaces = &mut cx.global_mut::<Surfaces>().0;
    let gone: Vec<_> = surfaces
        .keys()
        .filter(|id| !displays.contains(id))
        .copied()
        .collect();
    let closing: Vec<_> = gone
        .iter()
        .filter_map(|id| surfaces.remove(id).flatten())
        .collect();
    let new: Vec<_> = displays
        .into_iter()
        .filter(|id| !surfaces.contains_key(id))
        .collect();
    surfaces.extend(new.iter().map(|id| (*id, None)));

    for window in closing {
        close(window, cx);
    }
    for display in new {
        open_surface(display, cx);
    }
}

fn close(window: WindowHandle<Files>, cx: &mut App) {
    // It fails only if the compositor already took the surface.
    let _ = window.update(cx, |_, window, _| window.remove_window());
}

fn open_surface(display: DisplayId, cx: &mut App) {
    let options = WindowOptions {
        titlebar: None,
        display_id: Some(display),
        app_id: Some("com.system76.CosmicFilesDesktop".into()),
        window_background: WindowBackgroundAppearance::Transparent,
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "cosmic-files-desktop".into(),
            layer: Layer::Bottom,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
        // All four edges are anchored, so the compositor picks the size.
        window_bounds: Some(WindowBounds::Windowed(Default::default())),
        ..Default::default()
    };
    let location = Location::Desktop(
        cosmic_files::desktop_dir(),
        String::new(),
        Config::load().1.desktop,
    );
    let opening = cx.open_window(options, move |window, cx| {
        cx.new(|cx| Files::new(location, window, cx))
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| match opened {
            Ok(window) => match cx.global_mut::<Surfaces>().0.get_mut(&display) {
                Some(slot @ None) => *slot = Some(window),
                // The display went while the surface was opening.
                _ => close(window, cx),
            },
            Err(error) => {
                log::error!("failed to open the desktop surface: {error:#}");
                cx.global_mut::<Surfaces>().0.remove(&display);
            }
        });
    })
    .detach();
}

impl Files {
    pub(crate) fn render_desktop(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let height = f32::from(window.viewport_size().height) - 2.0 * PADDING;
        self.columns = (height / TILE_HEIGHT).floor().max(1.0) as usize;

        let theme = CosmicTheme::get(cx);
        // Names have to be readable over any wallpaper.
        let plate = rgba(theme.background(false).base).opacity(0.7);
        let on = rgba(theme.background(false).on);
        let count = self.shown.len();
        // Icons fill a column from the top before starting the next.
        let columns: Vec<_> = (0..count)
            .step_by(self.columns)
            .map(|first| {
                let tiles: Vec<_> = (first..(first + self.columns).min(count))
                    .map(|index| self.tile(index, Some(plate.into()), cx))
                    .collect();
                div().flex().flex_col().flex_none().children(tiles)
            })
            .collect();

        let view = div()
            .id("desktop")
            .size_full()
            .p(px(PADDING))
            .flex()
            .overflow_hidden()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            // Tiles stop their own presses, so this is the wallpaper.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|files, _, _, cx| {
                    files.browser.deselect();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|files, event: &gpui::MouseDownEvent, window, cx| {
                    files.browser.deselect();
                    files.open_menu(event.position, window, cx);
                }),
            );
        let actions = self.actions(div().size_full(), cx);
        let dialog = self
            .question
            .as_ref()
            .map(|question| question.render(&self.dialog_focus, cx));

        div()
            .size_full()
            .relative()
            .font_family(CosmicTheme::font_family(cx))
            .text_size(px(14.0))
            .text_color(on)
            .child(actions.child(view.children(columns)))
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .w(px(360.0))
                    .bg(plate)
                    .child(self.status(cx)),
            )
            .children(context_menu(&self.menu, self.menu_entries(), window, cx))
            .children(dialog)
            .into_any_element()
    }
}
