// SPDX-License-Identifier: GPL-3.0-only

//! The questions the window asks, one at a time, over its content.

use std::path::PathBuf;

use cosmic_files::{
    TrashItem,
    archive::ArchiveType,
    config::{ContextActionPreset, Favorite},
    format_size,
    localize::message_count,
    mime_app::Mime,
    mounter::{AuthReply, MounterAuth},
    operation::{Operation, ReplaceRequest, ReplaceResult},
};
use cosmic_gpui::{
    Button, ButtonKind, CosmicTheme, Dropdown, NavItem, TextInput, TextInputEvent, body, caption,
    card, scroll, switch, title4,
};
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable, IntoElement, KeyBinding, SharedString,
    Subscription, Window, actions, div, prelude::*, px,
};

use crate::{
    properties::{PERMISSIONS, Properties, permission_id},
    rules::{BadName, new_path},
    text::{text, text_with},
    window::Files,
};

actions!(files_dialog, [Dismiss]);

/// A row for each of owner, group and other, with what they may do.
fn permission_rows(properties: &Properties, cx: &mut Context<Files>) -> Vec<gpui::Div> {
    let Some(mode) = properties.mode else {
        return Vec::new();
    };
    PERMISSIONS
        .into_iter()
        .map(|(who, shift)| {
            let labels = (0..8)
                .map(|bits| text(permission_id(bits)).to_string())
                .collect();
            let selected = usize::try_from((mode >> shift) & 0o7).ok();
            let files = cx.weak_entity();
            let choice = Dropdown::new(who, labels, selected, move |bits, window, cx| {
                let bits = u32::try_from(*bits).unwrap_or_default();
                // It fails only once the window has gone.
                let _ = files.update(cx, |files, cx| {
                    files.set_permissions(shift, bits, window, cx);
                });
            });
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(body(text(who)))
                .child(choice)
        })
        .collect()
}

const CONTEXT: &str = "FilesDialog";

pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([KeyBinding::new("escape", Dismiss, Some(CONTEXT))]);
}

pub enum Naming {
    NewFolder,
    NewFile,
    Rename { from: PathBuf },
}

pub enum Question {
    Name {
        naming: Naming,
        folder: PathBuf,
        input: Entity<TextInput>,
        _submitted: Subscription,
    },
    Delete(Vec<PathBuf>),
    DeleteFromTrash(Vec<TrashItem>),
    EmptyTrash,
    OpenWith {
        path: PathBuf,
        mime: Mime,
        /// Ids and names, the best first.
        apps: Vec<(String, String)>,
        always: bool,
    },
    Compress {
        paths: Vec<PathBuf>,
        folder: PathBuf,
        kind: ArchiveType,
        name: Entity<TextInput>,
        /// Only zip files can have one.
        password: Entity<TextInput>,
        _submitted: [Subscription; 2],
    },
    /// An archive turned out to be locked.
    Password {
        paths: Box<[PathBuf]>,
        to: PathBuf,
        input: Entity<TextInput>,
        _submitted: Subscription,
    },
    Properties(Properties),
    /// A file chooser is about to save over this file.
    Overwrite(PathBuf),
    Replace {
        request: ReplaceRequest,
        all: bool,
    },
    /// A new name for a favorite in the sidebar.
    SidebarLabel {
        index: usize,
        favorite: Favorite,
        input: Entity<TextInput>,
        _submitted: Subscription,
    },
    /// One of the user's commands asks to be confirmed before it runs.
    RunAction {
        action: ContextActionPreset,
        paths: Vec<PathBuf>,
    },
    /// A program or launcher that is not yet trusted to run.
    RunProgram {
        path: PathBuf,
        launcher: bool,
        /// The launcher's own action, if not its main command.
        action: Option<String>,
    },
    NetworkDrive {
        input: Entity<TextInput>,
        _submitted: Subscription,
    },
    /// A drive or server wants to know who is asking.
    MountAuth {
        message: String,
        username: Option<Entity<TextInput>>,
        domain: Option<Entity<TextInput>>,
        password: Option<Entity<TextInput>>,
        remember: Option<bool>,
        anonymous: Option<bool>,
        /// Dropped, it gives the mount up.
        reply: AuthReply,
        _submitted: Vec<Subscription>,
    },
}

impl Question {
    /// A prompt for a name, with `initial` typed in already.
    pub fn name(
        naming: Naming,
        folder: PathBuf,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Files>,
    ) -> Self {
        let input = cx.new(|cx| {
            let label = match naming {
                Naming::NewFolder => text("folder-name"),
                Naming::NewFile => text("file-name"),
                Naming::Rename { .. } => SharedString::default(),
            };
            let mut input = TextInput::new(label, cx).keep_text_on_escape();
            input.set_text(initial, cx);
            input
        });
        let submitted = submit_on_enter(&input, window, cx);
        Self::Name {
            naming,
            folder,
            input,
            _submitted: submitted,
        }
    }

    pub fn compress(
        paths: Vec<PathBuf>,
        folder: PathBuf,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Files>,
    ) -> Self {
        let name = cx.new(|cx| {
            let mut input = TextInput::new(text("file-name"), cx).keep_text_on_escape();
            input.set_text(initial, cx);
            input
        });
        let password = cx.new(|cx| TextInput::password(text("password"), cx).keep_text_on_escape());
        let _submitted = [
            submit_on_enter(&name, window, cx),
            submit_on_enter(&password, window, cx),
        ];
        Self::Compress {
            paths,
            folder,
            kind: ArchiveType::default(),
            name,
            password,
            _submitted,
        }
    }

    pub fn password(
        paths: Box<[PathBuf]>,
        to: PathBuf,
        window: &mut Window,
        cx: &mut Context<Files>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::password(text("password"), cx).keep_text_on_escape());
        let _submitted = submit_on_enter(&input, window, cx);
        Self::Password {
            paths,
            to,
            input,
            _submitted,
        }
    }

    pub fn sidebar_label(
        index: usize,
        favorite: Favorite,
        window: &mut Window,
        cx: &mut Context<Files>,
    ) -> Self {
        let name = favorite
            .display_name()
            .unwrap_or_else(|| text("filesystem").to_string());
        let input = cx.new(|cx| {
            let mut input = TextInput::new(text("change-sidebar-label"), cx).keep_text_on_escape();
            input.set_text(&name, cx);
            input
        });
        let _submitted = submit_on_enter(&input, window, cx);
        Self::SidebarLabel {
            index,
            favorite,
            input,
            _submitted,
        }
    }

    pub fn network_drive(window: &mut Window, cx: &mut Context<Files>) -> Self {
        let input =
            cx.new(|cx| TextInput::new(text("enter-server-address"), cx).keep_text_on_escape());
        let _submitted = submit_on_enter(&input, window, cx);
        Self::NetworkDrive { input, _submitted }
    }

    pub fn mount_auth(
        auth: MounterAuth,
        reply: AuthReply,
        window: &mut Window,
        cx: &mut Context<Files>,
    ) -> Self {
        let mut submitted = Vec::new();
        let mut field = |initial: Option<String>, label: &str, secret: bool| {
            let initial = initial?;
            let label = text(label);
            let input = cx.new(|cx| {
                let input = if secret {
                    TextInput::password(label, cx)
                } else {
                    TextInput::new(label, cx)
                };
                let mut input = input.keep_text_on_escape();
                input.set_text(&initial, cx);
                input
            });
            submitted.push(submit_on_enter(&input, window, cx));
            Some(input)
        };
        let username = field(auth.username_opt, "username", false);
        let domain = field(auth.domain_opt, "domain", false);
        let password = field(auth.password_opt, "password", true);
        Self::MountAuth {
            message: auth.message,
            username,
            domain,
            password,
            remember: auth.remember_opt,
            anonymous: auth.anonymous_opt,
            reply,
            _submitted: submitted,
        }
    }

    /// The operation a yes would start, or why it cannot.
    pub fn operation(&self, cx: &gpui::App) -> Result<Option<Operation>, BadName> {
        Ok(match self {
            Self::Name {
                naming,
                folder,
                input,
                ..
            } => {
                let name = input.read(cx).text();
                if let Naming::Rename { from } = naming
                    && from.file_name().is_some_and(|old| old == name)
                {
                    return Ok(None);
                }
                let path = new_path(folder, name)?;
                Some(match naming {
                    Naming::NewFolder => Operation::NewFolder { path },
                    Naming::NewFile => Operation::NewFile { path },
                    Naming::Rename { from } => Operation::Rename {
                        from: from.clone(),
                        to: path,
                    },
                })
            }
            Self::Delete(paths) => Some(Operation::PermanentlyDelete {
                paths: paths.clone().into_boxed_slice(),
            }),
            Self::DeleteFromTrash(items) => Some(Operation::DeleteTrash {
                items: items.clone(),
            }),
            Self::EmptyTrash => Some(Operation::EmptyTrash),
            Self::Compress {
                paths,
                folder,
                kind,
                name,
                password,
                ..
            } => {
                let name = name.read(cx).text();
                if name.is_empty() {
                    return Err(BadName::Empty);
                }
                let to = new_path(folder, &format!("{name}{}", kind.extension()))?;
                let password = password.read(cx).text();
                Some(Operation::Compress {
                    paths: paths.clone(),
                    to,
                    archive_type: *kind,
                    password: (*kind == ArchiveType::Zip && !password.is_empty())
                        .then(|| password.to_owned()),
                })
            }
            Self::Password {
                paths, to, input, ..
            } => {
                let password = input.read(cx).text();
                if password.is_empty() {
                    return Err(BadName::Empty);
                }
                Some(Operation::Extract {
                    paths: paths.clone(),
                    to: to.clone(),
                    password: Some(password.to_owned()),
                })
            }
            Self::OpenWith { .. }
            | Self::SidebarLabel { .. }
            | Self::RunAction { .. }
            | Self::RunProgram { .. }
            | Self::NetworkDrive { .. }
            | Self::MountAuth { .. }
            | Self::Properties(_)
            | Self::Overwrite(_)
            | Self::Replace { .. } => None,
        })
    }

    /// Where the keys should go while this is open.
    pub fn focus_handle(&self, fallback: &FocusHandle, cx: &gpui::App) -> FocusHandle {
        match self {
            Self::Name { input, .. }
            | Self::Password { input, .. }
            | Self::SidebarLabel { input, .. }
            | Self::NetworkDrive { input, .. } => input.focus_handle(cx),
            Self::MountAuth {
                username,
                domain,
                password,
                ..
            } => [username, domain, password]
                .into_iter()
                .flatten()
                .next()
                .map_or_else(|| fallback.clone(), |input| input.focus_handle(cx)),
            Self::Compress { name, .. } => name.focus_handle(cx),
            _ => fallback.clone(),
        }
    }

    pub fn render(&self, focus: &FocusHandle, cx: &mut Context<Files>) -> AnyElement {
        // There is nothing to call off when the panel only reports.
        let leave = match self {
            Self::Properties(_) => text("close"),
            _ => text("cancel"),
        };
        let cancel = Button::new("cancel", leave)
            .tab_index(0)
            .on_click(cx.listener(|files, _, window, cx| files.dismiss(window, cx)));
        let confirm = |label: SharedString, kind: ButtonKind, disabled: bool| {
            Button::new("confirm", label)
                .kind(kind)
                .tab_index(0)
                .disabled(disabled)
        };
        let mut content = div().flex().flex_col().gap(px(12.0));
        let mut buttons = vec![cancel.into_any_element()];
        match self {
            Self::Name { naming, input, .. } => {
                let checked = self.operation(cx);
                let (title, label) = match naming {
                    Naming::NewFolder => (text("create-new-folder"), text("create")),
                    Naming::NewFile => (text("create-new-file"), text("create")),
                    Naming::Rename { .. } => (text("rename-confirm"), text("rename-confirm")),
                };
                let problem = checked.as_ref().err().and_then(|bad| {
                    let id = bad.message_id()?;
                    Some(text_with(id, "filename", input.read(cx).text()))
                });
                content = content
                    .child(title4(title))
                    .child(input.clone())
                    .children(problem.map(caption));
                buttons.push(
                    confirm(label, ButtonKind::Suggested, checked.is_err())
                        .on_click(cx.listener(|files, _, window, cx| files.confirm(window, cx)))
                        .into_any_element(),
                );
            }
            Self::Delete(_) | Self::DeleteFromTrash(_) | Self::EmptyTrash => {
                let (title, warning) = match self {
                    Self::EmptyTrash => (text("empty-trash-title"), text("empty-trash-warning")),
                    Self::Delete(paths) => (
                        text("permanently-delete-question"),
                        text_with(
                            "permanently-delete-warning",
                            "target",
                            &describe(paths.iter().map(|p| {
                                p.file_name()
                                    .map_or_else(Default::default, |n| n.to_string_lossy())
                            })),
                        ),
                    ),
                    Self::DeleteFromTrash(items) => (
                        text("permanently-delete-question"),
                        text_with(
                            "permanently-delete-warning",
                            "target",
                            &describe(items.iter().map(|i| i.name.to_string_lossy())),
                        ),
                    ),
                    _ => unreachable!("the arms above are the only ones"),
                };
                content = content.child(title4(title)).child(body(warning));
                buttons.push(
                    confirm(text("delete"), ButtonKind::Destructive, false)
                        .on_click(cx.listener(|files, _, window, cx| files.confirm(window, cx)))
                        .into_any_element(),
                );
            }
            Self::OpenWith {
                path, apps, always, ..
            } => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let choices = apps.iter().map(|(id, name)| {
                    let id = id.clone();
                    NavItem::new(SharedString::from(id.clone()), name.clone()).on_click(
                        cx.listener(move |files, _, window, cx| {
                            files.open_with_app(&id, window, cx)
                        }),
                    )
                });
                content =
                    content
                        .child(title4(text_with("open-with-title", "name", &name)))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .h(px(280.0))
                                .child(scroll("apps", div().flex().flex_col().children(choices))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(switch("always", *always, cx).on_click(
                                    cx.listener(|files, _, _, cx| files.toggle_always(cx)),
                                ))
                                .child(body(text("always-use"))),
                        );
            }
            Self::Compress {
                kind,
                name,
                password,
                ..
            } => {
                let checked = self.operation(cx);
                let problem = checked.as_ref().err().and_then(|bad| {
                    let id = bad.message_id()?;
                    let typed = format!("{}{}", name.read(cx).text(), kind.extension());
                    Some(text_with(id, "filename", &typed))
                });
                let kinds = ArchiveType::all().iter().enumerate().map(|(index, each)| {
                    let each = *each;
                    Button::new(
                        ("archive", index),
                        SharedString::from(each.extension().to_owned()),
                    )
                    .kind(if each == *kind {
                        ButtonKind::Suggested
                    } else {
                        ButtonKind::Standard
                    })
                    .tab_index(0)
                    .on_click(cx.listener(move |files, _, _, cx| files.set_archive_type(each, cx)))
                });
                content = content
                    .child(title4(text("create-archive")))
                    .child(name.clone())
                    .child(div().flex().gap(px(8.0)).children(kinds))
                    .children((*kind == ArchiveType::Zip).then(|| password.clone()))
                    .children(problem.map(caption));
                buttons.push(
                    confirm(text("create"), ButtonKind::Suggested, checked.is_err())
                        .on_click(cx.listener(|files, _, window, cx| files.confirm(window, cx)))
                        .into_any_element(),
                );
            }
            Self::Password { input, .. } => {
                content = content
                    .child(title4(text("extract-password-required")))
                    .child(input.clone());
                buttons.push(
                    confirm(
                        text("extract-here"),
                        ButtonKind::Suggested,
                        self.operation(cx).is_err(),
                    )
                    .on_click(cx.listener(|files, _, window, cx| files.confirm(window, cx)))
                    .into_any_element(),
                );
            }
            Self::Properties(properties) => {
                content = content
                    .child(title4(properties.name.clone()))
                    .child(body(properties.size.clone()))
                    .children(properties.lines.iter().cloned().map(body))
                    .children(permission_rows(properties, cx));
            }
            Self::Overwrite(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                content = content
                    .child(title4(text_with("replace-title", "filename", &name)))
                    .child(body(text("replace-warning")));
                buttons.push(
                    confirm(text("replace"), ButtonKind::Destructive, false)
                        .on_click(cx.listener(|files, _, window, cx| files.confirm(window, cx)))
                        .into_any_element(),
                );
            }
            Self::SidebarLabel { input, .. } => {
                let empty = input.read(cx).text().trim().is_empty();
                content = content
                    .child(title4(text("change-sidebar-label")))
                    .child(input.clone());
                buttons.push(
                    confirm(text("save"), ButtonKind::Suggested, empty)
                        .on_click(cx.listener(|files, _, window, cx| files.confirm(window, cx)))
                        .into_any_element(),
                );
            }
            Self::RunAction { action, paths } => {
                let title = text_with("context-action-confirm-title", "name", &action.name);
                let warning = message_count("context-action-confirm-warning", "items", paths.len());
                content = content.child(title4(title)).children(warning.map(body));
                buttons.push(
                    confirm(text("run"), ButtonKind::Suggested, false)
                        .on_click(cx.listener(|files, _, window, cx| files.confirm(window, cx)))
                        .into_any_element(),
                );
            }
            Self::RunProgram { path, .. } => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                content = content
                    .child(title4(text("set-executable-and-launch")))
                    .child(body(text_with(
                        "set-executable-and-launch-description",
                        "name",
                        &name,
                    )));
                buttons.push(
                    confirm(text("set-and-launch"), ButtonKind::Suggested, false)
                        .on_click(cx.listener(|files, _, window, cx| files.confirm(window, cx)))
                        .into_any_element(),
                );
            }
            Self::NetworkDrive { input, .. } => {
                let empty = input.read(cx).text().trim().is_empty();
                content = content
                    .child(title4(text("add-network-drive")))
                    .child(input.clone())
                    .child(caption(text("network-drive-description")))
                    .child(
                        // The translation holds a table, one "name,prefix" per line.
                        div().flex().flex_col().children(
                            text("network-drive-schemes")
                                .lines()
                                .filter_map(|line| line.split_once(','))
                                .map(|(name, prefix)| {
                                    div()
                                        .flex()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(caption(name.to_owned()))
                                        .child(caption(prefix.to_owned()))
                                }),
                        ),
                    );
                buttons.push(
                    confirm(text("connect"), ButtonKind::Suggested, empty)
                        .on_click(cx.listener(|files, _, window, cx| files.confirm(window, cx)))
                        .into_any_element(),
                );
            }
            Self::MountAuth {
                message,
                username,
                domain,
                password,
                remember,
                anonymous,
                ..
            } => {
                content = content.child(body(message.clone()));
                if *anonymous == Some(true) {
                    // Nothing else to fill in.
                } else {
                    content = content
                        .children(username.clone())
                        .children(domain.clone())
                        .children(password.clone());
                }
                let option = |id: &'static str, label: &str, on: bool| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(switch(id, on, cx).on_click(
                            cx.listener(move |files, _, _, cx| files.toggle_auth(id, cx)),
                        ))
                        .child(body(text(label)))
                };
                let options = [
                    anonymous.map(|on| option("anonymous", "connect-anonymously", on)),
                    remember.map(|on| option("remember", "remember-password", on)),
                ];
                content = content.children(options.into_iter().flatten());
                buttons.push(
                    confirm(text("connect"), ButtonKind::Suggested, false)
                        .on_click(cx.listener(|files, _, window, cx| files.confirm(window, cx)))
                        .into_any_element(),
                );
            }
            Self::Replace { request, all } => {
                let describe = |label: &str, item: &cosmic_files::item::Item| {
                    let size = item.metadata.file_size().map(format_size);
                    body(format!(
                        "{}: {} {}",
                        text(label),
                        item.name,
                        size.unwrap_or_default()
                    ))
                };
                content = content
                    .child(title4(text_with(
                        "replace-title",
                        "filename",
                        &request.to.name,
                    )))
                    .child(body(text("replace-warning-operation")))
                    .child(describe("original-file", &request.to))
                    .child(describe("replace-with", &request.from));
                if request.multiple {
                    content = content.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(switch("all", *all, cx).on_click(
                                cx.listener(|files, _, _, cx| files.toggle_apply_to_all(cx)),
                            ))
                            .child(body(format!(
                                "{} ({})",
                                text("apply-to-all"),
                                request.conflict_count
                            ))),
                    );
                }
                let all = *all;
                let answer = |id: &'static str, label: &str, result: fn(bool) -> ReplaceResult| {
                    Button::new(id, text(label))
                        .tab_index(0)
                        .on_click(cx.listener(move |files, _, window, cx| {
                            files.answer(result(all), window, cx)
                        }))
                };
                buttons.push(answer("skip", "skip", ReplaceResult::Skip).into_any_element());
                buttons.push(
                    answer("keep-both", "keep-both", |_| ReplaceResult::KeepBoth)
                        .into_any_element(),
                );
                buttons.push(
                    answer("replace", "replace", ReplaceResult::Replace)
                        .kind(ButtonKind::Suggested)
                        .into_any_element(),
                );
            }
        }
        let scrim = CosmicTheme::get(cx).background(false).base;
        div()
            .key_context(CONTEXT)
            .track_focus(focus)
            .on_action(cx.listener(|files, _: &Dismiss, window, cx| files.dismiss(window, cx)))
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(cosmic_gpui::rgba(scrim).opacity(0.7))
            .child(
                card(cx).w(px(460.0)).p(px(24.0)).child(
                    content.child(div().flex().justify_end().gap(px(8.0)).children(buttons)),
                ),
            )
            .into_any_element()
    }
}

/// One name, or how many there are.
fn describe<'a>(mut names: impl ExactSizeIterator<Item = std::borrow::Cow<'a, str>>) -> String {
    match (names.len(), names.next()) {
        (1, Some(name)) => format!("\u{201c}{name}\u{201d}"),
        (count, _) => text_with("selected-items", "items", &count.to_string()).to_string(),
    }
}

fn submit_on_enter(
    input: &Entity<TextInput>,
    window: &mut Window,
    cx: &mut Context<Files>,
) -> Subscription {
    cx.subscribe_in(input, window, |files, _, event, window, cx| match event {
        TextInputEvent::Submitted => files.confirm(window, cx),
        // The message under the field follows what is typed.
        TextInputEvent::Changed => cx.notify(),
    })
}
