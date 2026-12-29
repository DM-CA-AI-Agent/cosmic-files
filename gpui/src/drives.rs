// SPDX-License-Identifier: GPL-3.0-only

//! Removable and network drives, from the same mounter upstream COSMIC Files uses.

use cosmic_files::{
    location::Location,
    mounter::{MOUNTERS, MounterItem, MounterMessage},
};
use cosmic_gpui::{NavItem, icon_button};
use futures::StreamExt;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, Context, Entity, Global, IntoElement, WeakEntity,
    Window, div, prelude::*, px,
};

use crate::{dialog::Question, text::text, window::Files};

/// The drives there are, shared by every window.
#[derive(Default)]
pub(crate) struct Drives {
    items: Vec<MounterItem>,
    /// The window that last asked to mount something. Questions and errors are
    /// its to show.
    asker: Option<(AnyWindowHandle, WeakEntity<Files>)>,
}

struct Shared(Entity<Drives>);

impl Global for Shared {}

impl Drives {
    /// Starts listening to the mounter the first time it is called.
    pub(crate) fn shared(cx: &mut App) -> Entity<Self> {
        if let Some(shared) = cx.try_global::<Shared>() {
            return shared.0.clone();
        }
        let drives = cx.new(|cx| {
            for mounter in MOUNTERS.values() {
                let mut events = mounter.watch();
                cx.spawn(async move |this, cx| {
                    while let Some(event) = events.next().await {
                        if this
                            .update(cx, |this: &mut Self, cx| this.on(event, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                })
                .detach();
            }
            Self::default()
        });
        cx.set_global(Shared(drives.clone()));
        drives
    }

    fn ask_in(
        &self,
        cx: &mut Context<Self>,
        show: impl FnOnce(&mut Files, &mut Window, &mut Context<Files>) + 'static,
    ) {
        let Some((window, files)) = self.asker.clone() else {
            return;
        };
        // After this update, so the window's content can read the drives.
        cx.defer(move |cx| {
            // It fails only once the window has gone, and then there is nobody to ask.
            let _ = window.update(cx, |_, window, cx| {
                let _ = files.update(cx, |files, cx| show(files, window, cx));
            });
        });
    }

    fn on(&mut self, event: MounterMessage, cx: &mut Context<Self>) {
        match event {
            MounterMessage::Items(items) => {
                self.items = items;
                cx.notify();
            }
            // With nobody to ask, dropping the reply gives the mount up.
            MounterMessage::NetworkAuth(_, auth, reply) => {
                self.ask_in(cx, move |files, window, cx| {
                    let question = Question::mount_auth(auth, reply, window, cx);
                    files.ask(question, window, cx);
                });
            }
            MounterMessage::MountResult(item, Ok(true)) => {
                if let Some(path) = item.path() {
                    self.ask_in(cx, move |files, window, cx| {
                        files.go_to(Location::Path(path), window, cx);
                    });
                }
            }
            MounterMessage::MountResult(_, Err(error))
            | MounterMessage::NetworkResult(_, Err(error)) => {
                self.ask_in(cx, move |files, _, cx| {
                    let message = format!("{}: {error}", text("mount-error"));
                    files.fail(message.into(), cx);
                });
            }
            // A cancelled question, or a change the folder watch will see.
            MounterMessage::MountResult(_, Ok(false))
            | MounterMessage::NetworkResult(_, Ok(_))
            | MounterMessage::TrashChanged => {}
        }
    }
}

impl Files {
    /// Makes this the window that a server's questions, such as a password, go to.
    pub(crate) fn asking(&self, window: &Window, cx: &mut Context<Self>) {
        let asker = (window.window_handle(), cx.weak_entity());
        Drives::shared(cx).update(cx, |drives, _| drives.asker = Some(asker));
    }

    fn open_drive(&mut self, item: MounterItem, window: &mut Window, cx: &mut Context<Self>) {
        if item.is_mounted() {
            if let Some(path) = item.path() {
                self.go_to(Location::Path(path), window, cx);
            }
            return;
        }
        self.asking(window, cx);
        for mounter in MOUNTERS.values() {
            cx.background_spawn(mounter.attach(item.clone())).detach();
        }
    }

    /// Mounts the server at `uri` and goes to it.
    pub(crate) fn connect(&mut self, uri: String, window: &mut Window, cx: &mut Context<Self>) {
        self.asking(window, cx);
        let Some(mounter) = MOUNTERS.values().next() else {
            self.fail(text("network-drive-error"), cx);
            return;
        };
        let connected = mounter.connect(uri.clone());
        cx.spawn_in(window, async move |this, cx| {
            // A failure is reported through the mounter's events.
            if !connected.await {
                return;
            }
            let found = cx
                .background_spawn(async move {
                    MOUNTERS.values().find_map(|mounter| mounter.dir_info(&uri))
                })
                .await;
            // It fails only once the window has gone.
            let _ = this.update_in(cx, |files, window, cx| {
                match found.and_then(|(_, _, path)| path) {
                    Some(path) => files.go_to(Location::Path(path), window, cx),
                    // Without gvfs's file system there is no path to browse.
                    None => files.fail(text("network-drive-error"), cx),
                }
            });
        })
        .detach();
    }

    /// The sidebar rows for drives.
    pub(crate) fn drive_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let items = Drives::shared(cx).read(cx).items.clone();
        let location = self.browser.location().clone();
        let choosing = self.is_choosing();
        let mut rows: Vec<AnyElement> = items
            .into_iter()
            // A mount with no path cannot be browsed.
            .filter(|item| !item.is_mounted() || item.path().is_some())
            .enumerate()
            .map(|(index, item)| {
                let here = item
                    .path()
                    .is_some_and(|path| location == Location::Path(path));
                let eject = (item.is_mounted() && !choosing).then(|| {
                    let item = item.clone();
                    icon_button(("eject", index), "media-eject-symbolic", "\u{23cf}", cx).on_click(
                        cx.listener(move |files, _, window, cx| {
                            let shown = item.path();
                            if let (Some(shown), Location::Path(at)) =
                                (&shown, files.browser.location())
                                && at.starts_with(shown)
                            {
                                // Looking at it would keep it busy.
                                if let Some(home) = dirs::home_dir() {
                                    files.go_to(Location::Path(home), window, cx);
                                }
                            }
                            for mounter in MOUNTERS.values() {
                                mounter.detach(item.clone());
                            }
                        }),
                    )
                });
                let open = item.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div().flex_1().min_w_0().child(
                            NavItem::new(("drive", index), item.name())
                                .active(here)
                                .on_click(cx.listener(move |files, _, window, cx| {
                                    files.open_drive(open.clone(), window, cx);
                                })),
                        ),
                    )
                    .children(eject)
                    .into_any_element()
            })
            .collect();
        if !choosing {
            rows.push(
                NavItem::new("add-network-drive", text("add-network-drive"))
                    .on_click(cx.listener(|files, _, window, cx| {
                        let question = Question::network_drive(window, cx);
                        files.ask(question, window, cx);
                    }))
                    .into_any_element(),
            );
        }
        rows
    }
}
