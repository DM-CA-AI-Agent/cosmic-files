// SPDX-License-Identifier: GPL-3.0-only

//! Dragging files: within the window they are moved (Ctrl copies), and files
//! dropped from somewhere else are copied, so that nothing is taken from its
//! owner by surprise.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use cosmic_gpui::{CosmicTheme, rgba};
use gpui::{
    App, Context, Div, ExternalDragPayload, ExternalPaths, FileDragPaths, IntoElement, Render,
    SharedString, Stateful, WeakEntity, Window, div, prelude::*, px,
};

use crate::{browser::Row, rules::goes_into_itself, text::text, window::Files};

/// The files being dragged, each with whether it is a folder.
#[derive(Clone)]
pub(crate) struct Dragged(pub Arc<[(PathBuf, bool)]>);

/// What follows the pointer.
struct Preview(SharedString);

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layer = CosmicTheme::get(cx).primary(false);
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(8.0))
            .bg(rgba(layer.component.base))
            .text_color(rgba(layer.component.on))
            .child(self.0.clone())
    }
}

/// Lets `element` be picked up, also into other applications.
pub(crate) fn source(element: Stateful<Div>, dragged: Dragged) -> Stateful<Div> {
    element
        .on_drag(dragged, |dragged, _, _, cx| {
            let name = match &*dragged.0 {
                [(path, _)] => path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                files => format!("{} \u{00d7}", files.len()),
            };
            cx.new(|_| Preview(name.into()))
        })
        .external_drag_payload(|dragged: &Dragged, _, _| {
            Some(ExternalDragPayload::Files(FileDragPaths::new(
                dragged.0.iter().cloned(),
            )))
        })
}

/// Lets files be dropped into `folder` by dropping them on `element`.
pub(crate) fn target(
    element: Stateful<Div>,
    folder: PathBuf,
    files: WeakEntity<Files>,
) -> Stateful<Div> {
    // An accent wash: the list hover colour is clear in the default theme.
    let lit = |style: gpui::StyleRefinement, cx: &mut App| {
        let mut wash = rgba(CosmicTheme::get(cx).accent.base);
        wash.a = 0.25;
        style.bg(wash)
    };
    let (inside, outside) = (files.clone(), files);
    let other = folder.clone();
    element
        .drag_over::<Dragged>(move |style, _, _, cx| lit(style, cx))
        .drag_over::<ExternalPaths>(move |style, _, _, cx| lit(style, cx))
        .on_drop(move |dragged: &Dragged, window, cx| {
            let paths = dragged.0.iter().map(|(path, _)| path.clone()).collect();
            let copy = window.modifiers().control;
            // It fails only once the window has gone.
            let _ = inside.update(cx, |files, cx| {
                files.transfer(paths, folder.clone(), !copy, window, cx);
            });
        })
        .on_drop(move |dropped: &ExternalPaths, window, cx| {
            let paths = dropped.paths().to_vec();
            let _ = outside.update(cx, |files, cx| {
                files.transfer(paths, other.clone(), false, window, cx);
            });
        })
}

/// Makes the row or tile of `row` a drag source, and a drop target if it is a
/// folder. A selected one takes the whole `selection` with it.
pub(crate) fn wire(
    element: Stateful<Div>,
    row: &Row,
    selected: bool,
    selection: &Dragged,
    files: &WeakEntity<Files>,
) -> Stateful<Div> {
    let Some(path) = &row.path else {
        return element;
    };
    let dragged = if selected {
        selection.clone()
    } else {
        Dragged(Arc::from([(path.clone(), row.is_dir)]))
    };
    let element = source(element, dragged);
    if row.is_dir {
        target(element, path.clone(), files.clone())
    } else {
        element
    }
}

/// The files of `paths` that dropping on `to` would change anything for, or an
/// error if a folder would go into itself.
fn worth_moving(paths: Vec<PathBuf>, to: &Path) -> Result<Vec<PathBuf>, ()> {
    if paths.iter().any(|path| path == to) || goes_into_itself(&paths, to) {
        return Err(());
    }
    Ok(paths
        .into_iter()
        .filter(|path| path.parent() != Some(to))
        .collect())
}

impl Files {
    pub(crate) fn transfer(
        &mut self,
        paths: Vec<PathBuf>,
        to: PathBuf,
        cut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match worth_moving(paths, &to) {
            Ok(paths) if paths.is_empty() => {}
            Ok(paths) => self.copy_or_move(paths, to, cut, window, cx),
            Err(()) => self.fail(text("failed"), cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_that_changes_nothing_or_loops_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        std::fs::create_dir_all(at("a/b")).unwrap();
        std::fs::write(at("f"), "").unwrap();

        assert_eq!(worth_moving(vec![at("f")], folder.path()), Ok(vec![]));
        assert_eq!(worth_moving(vec![at("f")], &at("a")), Ok(vec![at("f")]));
        assert_eq!(worth_moving(vec![at("a")], &at("a")), Err(()));
        assert_eq!(worth_moving(vec![at("a")], &at("a/b")), Err(()));
    }
}
