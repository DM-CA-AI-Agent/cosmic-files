// SPDX-License-Identifier: GPL-3.0-only

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use cosmic_files::{
    archive::{ArchiveType, SUPPORTED_ARCHIVE_TYPES},
    config::{Config, Favorite, TypeToSearch},
    dialog::{DialogChoice, DialogKind},
    item::folder_name,
    location::{Location, SearchLocation},
    mime_app::{Mime, MimeAppCache},
    mounter::{MOUNTERS, MounterAuth},
    operation::{
        Controller, Operation, OperationErrorType, OperationSelection, ReplaceRequest,
        ReplaceResult,
    },
    view::View,
};
use cosmic_gpui::{
    Button, ButtonKind, Column, CosmicTheme, MenuEntry, MenuState, NavItem, Table, TextInput,
    TextInputEvent, caption, context_menu, header_bar, icon_button, progress_bar, resize_edges,
    rgba, scroll, switch, window_frame,
};
use futures::{StreamExt, channel::oneshot};
use gpui::{
    App, ClipboardEntry, ClipboardItem, ClipboardKind, Context, Entity, ExternalPaths, FocusHandle,
    Focusable, IntoElement, KeyBinding, KeyDownEvent, MouseButton, Pixels, Point, Render,
    ScrollStrategy, SharedString, Subscription, Task, UniformListScrollHandle, Window, actions,
    div, prelude::*, px,
};

use crate::{
    browser::{Browser, Keep, MODIFIED, Row, SIZE},
    chooser::{self, ChooserSettings, Outcome, Selection, matcher, outcome, plain_label},
    dialog::{Naming, Question},
    dnd::{self, Dragged},
    drives::Drives,
    launch,
    ops::{Event, Runner},
    places::{Place, is_favorite, places, toggle_favorite},
    properties::{Properties, folder_size, size_line, with_permission},
    rules::goes_into_itself,
    scan::scan,
    search::search,
    tabs::Tabs,
    text::{label, text},
    thumbs::{Thumbnails, thumbnail, wants_thumbnail},
    watch::{Watch, watch},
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
        ToggleHidden,
        ExtendNext,
        ExtendPrevious,
        ExtendFirst,
        ExtendLast,
        SelectAll,
        Deselect,
        NewFolder,
        NewFile,
        Rename,
        MoveToTrash,
        DeletePermanently,
        CopyFiles,
        CutFiles,
        PasteFiles,
        RestoreFromTrash,
        EmptyTrash,
        Find,
        ListView,
        GridView,
        SelectLeft,
        SelectRight,
        ExtendLeft,
        ExtendRight,
        OpenWith,
        ToggleFavorite,
        Compress,
        ExtractHere,
        ExtractTo,
        ShowProperties,
        NewTab,
        CloseTab,
        NextTab,
        PreviousTab,
        OpenInNewTab,
        ToggleSettings,
        EditLocation,
        PlaceOpenTab,
        PlaceOpenWindow,
        PlaceProperties,
        PlaceRename,
        PlaceRemove,
        ClearRecents
    ]
);

/// One of the user's own commands, by its position in the settings.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = files, no_json)]
pub struct RunContextAction {
    index: usize,
}

/// Something extra a launcher offers to do, by its id in the file.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = files, no_json)]
pub struct RunLauncherAction {
    id: String,
}

pub(crate) const CONTEXT: &str = "Files";
/// The width of the sidebar.
const SIDEBAR: f32 = 200.0;
/// The extra column of search results.
const FOLDER: usize = 4;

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
        KeyBinding::new("shift-down", ExtendNext, context),
        KeyBinding::new("shift-up", ExtendPrevious, context),
        KeyBinding::new("shift-home", ExtendFirst, context),
        KeyBinding::new("shift-end", ExtendLast, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("escape", Deselect, context),
        KeyBinding::new("ctrl-shift-n", NewFolder, context),
        KeyBinding::new("f2", Rename, context),
        KeyBinding::new("delete", MoveToTrash, context),
        KeyBinding::new("shift-delete", DeletePermanently, context),
        KeyBinding::new("ctrl-c", CopyFiles, context),
        KeyBinding::new("ctrl-x", CutFiles, context),
        KeyBinding::new("ctrl-v", PasteFiles, context),
        KeyBinding::new("ctrl-f", Find, context),
        KeyBinding::new("ctrl-1", ListView, context),
        KeyBinding::new("alt-enter", ShowProperties, context),
        KeyBinding::new("ctrl-2", GridView, context),
        KeyBinding::new("left", SelectLeft, context),
        KeyBinding::new("right", SelectRight, context),
        KeyBinding::new("shift-left", ExtendLeft, context),
        KeyBinding::new("shift-right", ExtendRight, context),
        KeyBinding::new("ctrl-,", ToggleSettings, context),
        KeyBinding::new("ctrl-l", EditLocation, context),
        KeyBinding::new("ctrl-t", NewTab, context),
        KeyBinding::new("ctrl-w", CloseTab, context),
        KeyBinding::new("ctrl-tab", NextTab, context),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, context),
    ]);
}

/// How long typing may pause before the next letter starts a new name.
const PREFIX_TIMEOUT: Duration = Duration::from_millis(1000);

/// The path that was typed: from the home folder if it starts with `~`, and from
/// the folder shown if it is relative.
fn typed_path(typed: &str, home: Option<PathBuf>, shown: Option<PathBuf>) -> Option<PathBuf> {
    if typed.is_empty() {
        return None;
    }
    if typed == "~" {
        return home;
    }
    if let Some(rest) = typed.strip_prefix("~/") {
        return Some(home?.join(rest));
    }
    let path = Path::new(typed);
    if path.is_absolute() {
        Some(path.to_path_buf())
    } else {
        Some(shown?.join(path))
    }
}

/// `paths` as other file managers expect to find them on the clipboard.
fn clipboard_files(paths: Vec<PathBuf>, cut: bool) -> ClipboardItem {
    let text = paths
        .iter()
        .map(|path| path.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\n");
    let mut item =
        ClipboardItem::new_string_with_metadata(text, if cut { "cut" } else { "copy" }.into());
    item.entries.insert(
        0,
        ClipboardEntry::ExternalPaths(ExternalPaths(paths.into_iter().collect())),
    );
    item
}

/// The files on the clipboard and whether they were cut. Text is never taken for
/// a file, even when it is a path.
fn pasted_files(item: &ClipboardItem) -> Option<(Vec<PathBuf>, bool)> {
    let paths = item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
        _ => None,
    })?;
    let cut = item.entries().iter().any(|entry| {
        matches!(entry, ClipboardEntry::String(text) if text.metadata.as_deref() == Some("cut"))
    });
    (!paths.is_empty()).then_some((paths, cut))
}

fn title(location: &Location) -> SharedString {
    match location {
        Location::Recents => text("recents"),
        Location::Trash => text("trash"),
        Location::Path(path) if path.parent().is_none() => "/".into(),
        Location::Path(path) | Location::Desktop(path, ..) => folder_name(path).0.into(),
        Location::Network(_, name, _) => name.clone().into(),
        other => other.to_string().into(),
    }
}

/// An operation that has not finished.
struct Running {
    id: u64,
    operation: Operation,
    /// Dropping this cancels the operation.
    controller: Controller,
}

/// The search box, while it is showing.
struct Search {
    input: Entity<TextInput>,
    /// Gathers the results. Replacing it stops the search before it.
    task: Option<Task<()>>,
    _events: Subscription,
}

/// The box for typing where to go, while it is showing.
struct LocationBar {
    input: Entity<TextInput>,
    _events: Subscription,
}

/// The extra state of a window that is choosing files for someone.
struct Chooser {
    kind: DialogKind,
    settings: ChooserSettings,
    /// The name to save as.
    name: Option<Entity<TextInput>>,
    answer: Option<oneshot::Sender<Selection>>,
    _name_events: Option<Subscription>,
}

pub struct Files {
    /// The tab on screen.
    pub(crate) browser: Browser,
    tabs: Tabs<Browser>,
    /// The selected files as a drag would take them, refreshed on each draw.
    pub(crate) selection: Dragged,
    /// The rows as last arranged, shared with the table's callbacks.
    pub(crate) shown: Arc<[Row]>,
    pub(crate) focus: FocusHandle,
    pub(crate) dialog_focus: FocusHandle,
    pub(crate) scroll: UniformListScrollHandle,
    error: Option<SharedString>,
    /// `None` when the operation thread could not be started.
    runner: Option<Runner>,
    running: Vec<Running>,
    next_id: u64,
    pub(crate) question: Option<Question>,
    /// Questions that came while another was open.
    waiting: VecDeque<Question>,
    pub(crate) menu: Entity<MenuState>,
    /// The sidebar entry the menu is for; `None` when it is about the files.
    menu_place: Option<Place>,
    chooser: Option<Chooser>,
    search: Option<Search>,
    pub(crate) config: Config,
    pub(crate) settings_open: bool,
    location_bar: Option<LocationBar>,
    /// What has been typed to pick a file by name, and when the last of it was.
    prefix: (String, Instant),
    view: View,
    /// How many columns the grid had when last drawn.
    pub(crate) columns: usize,
    /// Makes thumbnails for what is listed. Replacing it stops the last one.
    thumbnails: Option<Task<()>>,
    pub(crate) pictures: Arc<Thumbnails>,
    /// Read the first time it is needed.
    apps: Option<MimeAppCache>,
    /// The folder being watched, and the task that reloads when it changes.
    watching: Option<(PathBuf, Watch, Task<()>)>,
}

impl Files {
    pub fn new(location: Location, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let menu = cx.new(|_| MenuState::default());
        cx.observe(&menu, |_, _, cx| cx.notify()).detach();
        let drives = Drives::shared(cx);
        cx.observe(&drives, |_, _, cx| cx.notify()).detach();
        let runner = Runner::new()
            .inspect_err(|error| log::error!("cannot run file operations: {error}"))
            .ok();
        // Closing cancels what is running, which could leave a copy half done.
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |files, cx| {
                let idle = files.running.is_empty();
                if !idle {
                    cx.notify();
                }
                idle
            })
            .unwrap_or(true)
        });
        let config = Config::load().1;
        let mut browser = Browser::new(location);
        browser.show_hidden = config.tab.show_hidden;
        let mut files = Self {
            browser,
            tabs: Tabs::default(),
            selection: Dragged(Arc::from([])),
            shown: Arc::from([]),
            focus,
            dialog_focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            error: None,
            runner,
            running: Vec::new(),
            next_id: 0,
            question: None,
            waiting: VecDeque::new(),
            menu,
            menu_place: None,
            chooser: None,
            search: None,
            settings_open: false,
            location_bar: None,
            prefix: (String::new(), Instant::now()),
            view: config.tab.view,
            config,
            columns: 1,
            thumbnails: None,
            pictures: Arc::default(),
            apps: None,
            watching: None,
        };
        files.load(window, cx);
        files
    }

    pub(crate) fn chooser(
        location: Location,
        settings: ChooserSettings,
        answer: oneshot::Sender<Selection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut files = Self::new(location, window, cx);
        let kind = settings.kind.clone();
        let (name, events) = match &kind {
            DialogKind::SaveFile { filename } => {
                let input = cx.new(|cx| {
                    let mut input = TextInput::new(text("file-name"), cx).keep_text_on_escape();
                    input.set_text(filename, cx);
                    input
                });
                let events =
                    cx.subscribe_in(&input, window, |files, _, event, window, cx| match event {
                        TextInputEvent::Submitted => files.accept(window, cx),
                        TextInputEvent::Changed => cx.notify(),
                    });
                window.focus(&input.focus_handle(cx), cx);
                (Some(input), Some(events))
            }
            _ => (None, None),
        };
        files.chooser = Some(Chooser {
            kind,
            settings,
            name,
            answer: Some(answer),
            _name_events: events,
        });
        files.apply_filter(cx);
        files.load(window, cx);
        files
    }

    fn apply_filter(&mut self, cx: &mut Context<Self>) {
        let Some(chooser) = &self.chooser else {
            return;
        };
        let settings = &chooser.settings;
        let keep = settings
            .filter
            .and_then(|i| settings.filters.get(i))
            .map(matcher);
        // A folder chooser has no use for files.
        let keep: Option<Keep> = if chooser.kind.is_dir() {
            Some(Box::new(|row| row.is_dir))
        } else {
            keep
        };
        self.browser.set_filter(keep);
        self.refresh(cx);
    }

    fn cycle_filter(&mut self, cx: &mut Context<Self>) {
        if let Some(chooser) = &mut self.chooser
            && !chooser.settings.filters.is_empty()
        {
            let count = chooser.settings.filters.len();
            let next = chooser.settings.filter.map_or(0, |i| (i + 1) % count);
            chooser.settings.filter = Some(next);
            self.apply_filter(cx);
        }
    }

    /// Ticks a box, or moves a list of options on by one.
    fn change_choice(&mut self, index: usize, cx: &mut Context<Self>) {
        let choice = self
            .chooser
            .as_mut()
            .and_then(|chooser| chooser.settings.choices.get_mut(index));
        match choice {
            Some(DialogChoice::CheckBox { value, .. }) => *value = !*value,
            Some(DialogChoice::ComboBox {
                options, selected, ..
            }) if !options.is_empty() => {
                *selected = Some(selected.map_or(0, |i| (i + 1) % options.len()));
            }
            _ => return,
        }
        cx.notify();
    }

    fn outcome(&self, cx: &App) -> Outcome {
        let Some(chooser) = &self.chooser else {
            return Outcome::Nothing;
        };
        let selected: Vec<&Row> = self.browser.selection().collect();
        let name = chooser
            .name
            .as_ref()
            .map_or("", |input| input.read(cx).text());
        outcome(&chooser.kind, self.folder().as_deref(), &selected, name)
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.question.is_some() {
            return;
        }
        match self.outcome(cx) {
            Outcome::Accept(paths) => self.finish_choosing(paths, window),
            Outcome::Navigate(folder) => self.go_to(Location::Path(folder), window, cx),
            Outcome::ConfirmReplace(path) => self.ask(Question::Overwrite(path), window, cx),
            Outcome::Nothing => {}
        }
    }

    pub(crate) fn finish_choosing(&mut self, paths: Vec<PathBuf>, window: &mut Window) {
        if let Some(chooser) = &mut self.chooser
            && let Some(answer) = chooser.answer.take()
        {
            // Nobody listening means the app gave up on the question.
            let _ = answer.send(Selection {
                paths,
                filter: chooser.settings.filter,
                choices: chooser.settings.choices.clone(),
            });
        }
        window.remove_window();
    }

    /// Reloads when the folder shown changes on disk.
    fn watch_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.folder();
        if self.watching.as_ref().map(|(path, ..)| path) == folder.as_ref() {
            return;
        }
        self.watching = folder.and_then(|folder| {
            let (watching, mut changes) = watch(&folder)?;
            let reload = cx.spawn_in(window, async move |this, cx| {
                while changes.next().await.is_some() {
                    if this
                        .update_in(cx, |files, window, cx| files.load(window, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            });
            Some((folder, watching, reload))
        });
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.shown = (0..self.browser.len())
            .filter_map(|i| self.browser.row(i).cloned())
            .collect();
        cx.notify();
    }

    /// Scans the current location without holding up the window.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.set_window_title(&self.window_title());
        self.watch_folder(window, cx);
        // A change on disk or a finished operation runs the search again.
        if !self.search_term(cx).is_empty() {
            self.run_search(cx);
            return;
        }
        // Scanning a server may mount it first, which can need a password.
        if matches!(self.browser.location(), Location::Network(..)) {
            self.asking(window, cx);
        }
        let generation = self.browser.start_loading();
        let location = self.browser.location().clone();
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
                    this.make_thumbnails(cx);
                    if let Some(cursor) = this.browser.cursor() {
                        this.reveal(cursor);
                    }
                }
            });
        })
        .detach();
    }

    fn navigated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.search = None;
        self.load(window, cx);
    }

    pub(crate) fn go_to(
        &mut self,
        location: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The desktop stays where it is; somewhere else gets a window of its own.
        if self.is_desktop() {
            crate::open_window(location, cx);
            return;
        }
        if self.browser.go_to(location) {
            self.location_bar = None;
            self.navigated(window, cx);
        }
    }

    /// A file chooser and the desktop show one place at a time.
    fn has_tabs(&self) -> bool {
        self.chooser.is_none() && !self.is_desktop()
    }

    fn open_tab(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_tabs() {
            return;
        }
        let mut browser = Browser::new(location);
        browser.sort = self.browser.sort;
        browser.show_hidden = self.browser.show_hidden;
        self.tabs.open(&mut self.browser, browser);
        self.switched(window, cx);
    }

    fn switch_tab(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let hidden = self.browser.show_hidden;
        if self.tabs.switch(&mut self.browser, to) {
            // Hidden files are shown or not for the window as a whole.
            if self.browser.show_hidden != hidden {
                self.browser.toggle_hidden();
            }
            self.switched(window, cx);
        }
    }

    /// Closing the only tab closes the window.
    fn close_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let shown = at == self.tabs.active();
        let hidden = self.browser.show_hidden;
        if self.tabs.close(&mut self.browser, at) {
            if self.browser.show_hidden != hidden {
                self.browser.toggle_hidden();
            }
            if shown {
                self.switched(window, cx);
            } else {
                cx.notify();
            }
        } else if self.has_tabs() && self.running.is_empty() {
            window.remove_window();
        }
    }

    fn switched(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll = UniformListScrollHandle::new();
        self.navigated(window, cx);
        window.focus(&self.focus, cx);
    }

    fn tab_bar(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if self.tabs.count() < 2 {
            return None;
        }
        let theme = CosmicTheme::get(cx);
        let lit = rgba(theme.background(false).component.hover);
        let active = self.tabs.active();
        let tabs: Vec<(SharedString, Option<PathBuf>)> = self
            .tabs
            .all(&self.browser)
            .map(|browser| {
                let folder = match browser.location() {
                    Location::Path(path) => Some(path.clone()),
                    _ => None,
                };
                (title(browser.location()), folder)
            })
            .collect();
        let this = cx.weak_entity();
        let bar = div()
            .flex()
            .flex_none()
            .gap(px(4.0))
            .px(px(8.0))
            .pb(px(4.0));
        Some(
            bar.children(tabs.into_iter().enumerate().map(|(index, (name, folder))| {
                let tab =
                    div()
                        .id(("tab", index))
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .max_w(px(220.0))
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(2.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .when(index == active, |tab| tab.bg(lit))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.switch_tab(index, window, cx);
                        }))
                        .child(div().truncate().child(name))
                        .child(div().id(("close-tab", index)).child("\u{d7}").on_click(
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(index, window, cx);
                            }),
                        ));
                match folder {
                    Some(folder) => dnd::target(tab, folder, this.clone()),
                    None => tab,
                }
            })),
        )
    }

    /// A key that no command is bound to, pressed in the list.
    fn typed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = &event.keystroke.modifiers;
        if held.control || held.alt || held.platform || held.function {
            return;
        }
        if self.question.is_some() || !self.focus.is_focused(window) {
            return;
        }
        let Some(typed) = event
            .keystroke
            .key_char
            .clone()
            .filter(|typed| !typed.chars().any(char::is_control))
        else {
            return;
        };
        if self.config.type_to_search != TypeToSearch::SelectByPrefix && typed.trim().is_empty() {
            return;
        }
        match self.config.type_to_search {
            TypeToSearch::Recursive => {
                let term = self.search_term(cx) + &typed;
                self.find(window, cx);
                if let Some(search) = &self.search {
                    search
                        .input
                        .clone()
                        .update(cx, |input, cx| input.set_text(&term, cx));
                    self.search_changed(window, cx);
                }
            }
            TypeToSearch::EnterPath => {
                if let Some(folder) = self.folder() {
                    let path = folder.join(&typed);
                    self.edit_location(path.to_string_lossy().into_owned(), window, cx);
                }
            }
            TypeToSearch::SelectByPrefix => {
                if self.prefix.1.elapsed() >= PREFIX_TIMEOUT {
                    self.prefix.0.clear();
                }
                self.prefix.0.push_str(&typed.to_lowercase());
                self.prefix.1 = Instant::now();
                let found = self
                    .shown
                    .iter()
                    .position(|row| row.name.to_lowercase().starts_with(&self.prefix.0));
                if let Some(index) = found {
                    self.browser.click(index, false, false);
                    self.reveal(index);
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }

    fn edit_location(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_desktop() {
            return;
        }
        let input = cx.new(|cx| {
            let mut input =
                TextInput::new(text("type-to-search-enter-path"), cx).keep_text_on_escape();
            input.set_text(&path, cx);
            input
        });
        let events = cx.subscribe_in(&input, window, |files, input, event, window, cx| {
            if let TextInputEvent::Submitted = event {
                let typed = input.read(cx).text().to_owned();
                files.go_to_typed(&typed, window, cx);
            }
        });
        window.focus(&input.focus_handle(cx), cx);
        self.location_bar = Some(LocationBar {
            input,
            _events: events,
        });
        cx.notify();
    }

    fn go_to_typed(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        // An address such as `smb://host/share` is mounted and browsed.
        let typed = typed.trim();
        if typed.contains("://") && !typed.starts_with("file://") {
            self.location_bar = None;
            window.focus(&self.focus, cx);
            let uri = typed.to_owned();
            self.go_to(Location::Network(uri.clone(), uri, None), window, cx);
            cx.notify();
            return;
        }
        let path = typed_path(typed, dirs::home_dir(), self.folder());
        let folder = match &path {
            Some(path) if path.is_dir() => Some(path.clone()),
            // A file is shown where it is, not opened.
            Some(path) if path.is_file() => path.parent().map(Path::to_path_buf),
            _ => None,
        };
        let Some(folder) = folder else {
            self.fail(text("failed"), cx);
            return;
        };
        self.location_bar = None;
        window.focus(&self.focus, cx);
        self.go_to(Location::Path(folder), window, cx);
        cx.notify();
    }

    fn search_term(&self, cx: &App) -> String {
        self.search.as_ref().map_or_else(String::new, |search| {
            search.input.read(cx).text().to_owned()
        })
    }

    /// The place a search from here would look in.
    fn search_place(&self) -> Option<SearchLocation> {
        match self.browser.location() {
            Location::Path(path) => Some(SearchLocation::Path(path.clone())),
            Location::Recents => Some(SearchLocation::Recents),
            Location::Trash => Some(SearchLocation::Trash),
            _ => None,
        }
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_place().is_none() {
            return;
        }
        if self.search.is_none() {
            // Escape is left for the window, which closes the box.
            let input = cx.new(|cx| TextInput::new(text("search"), cx).keep_text_on_escape());
            let events = cx.subscribe_in(&input, window, |files, _, event, window, cx| {
                match event {
                    TextInputEvent::Changed => files.search_changed(window, cx),
                    // Enter moves to the results, where the arrows work.
                    TextInputEvent::Submitted => {
                        window.focus(&files.focus, cx);
                        files.move_selection(|b| b.select_first(false), cx);
                    }
                }
            });
            self.search = Some(Search {
                input,
                task: None,
                _events: events,
            });
        }
        if let Some(search) = &self.search {
            window.focus(&search.input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            window.focus(&self.focus, cx);
            self.browser.deselect();
            self.load(window, cx);
        }
    }

    fn search_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_term(cx).is_empty() {
            if let Some(search) = &mut self.search {
                search.task = None;
            }
            self.load(window, cx);
        } else {
            self.run_search(cx);
        }
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let term = self.search_term(cx);
        let Some(place) = self.search_place() else {
            return;
        };
        let show_hidden = self.browser.show_hidden;
        let generation = self.browser.start_results();
        self.refresh(cx);
        let task = cx.spawn(async move |this, cx| {
            // Waits for a pause in the typing before walking the disk.
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let mut results = search(place, term, show_hidden).ready_chunks(500);
            while let Some(rows) = results.next().await {
                let current = this.update(cx, |this, cx| {
                    let current = this.browser.add_results(generation, rows);
                    this.refresh(cx);
                    current
                });
                if !matches!(current, Ok(true)) {
                    return;
                }
                // Lets the rows pile up, so the list is not re-sorted for each one.
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                this.browser.finish_results(generation);
                this.make_thumbnails(cx);
                cx.notify();
            });
        });
        if let Some(search) = &mut self.search {
            search.task = Some(task);
        }
    }

    pub(crate) fn open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.browser.row(index) else {
            return;
        };
        if let Some(location) = row.network.clone().filter(|_| row.is_dir) {
            self.go_to(location, window, cx);
            return;
        }
        let Some(path) = row.path.clone() else {
            // The only folder without a path is the desktop's trash icon.
            if row.is_dir && self.is_desktop() {
                self.go_to(Location::Trash, window, cx);
            }
            return;
        };
        if row.is_dir {
            self.go_to(Location::Path(path), window, cx);
        } else if self.chooser.is_some() {
            self.accept(window, cx);
        } else {
            let mime = row.mime.clone();
            self.launch(&path, &mime, window, cx);
        }
    }

    /// Opens a file: programs and launchers are run, the rest go to their app.
    fn launch(
        &mut self,
        path: &std::path::Path,
        mime: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if launch::is_program(mime) {
            let launcher = mime == launch::LAUNCHER;
            if launcher && !launch::trusted(path) {
                self.ask_to_run(path, launcher, None, window, cx);
            } else {
                self.run_program(path, launcher, None, window, cx);
            }
            return;
        }
        match open::that_detached(path) {
            Ok(()) => self.remember(path),
            Err(error) => {
                log::warn!("failed to open {}: {error}", path.display());
                self.error = Some(format!("{}: {error}", path.display()).into());
                cx.notify();
            }
        }
    }

    fn run_program(
        &mut self,
        path: &Path,
        launcher: bool,
        action: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match launch::run(path, launcher, action.as_deref()) {
            Ok(()) => self.remember(path),
            // A program that is not yet allowed to run.
            Err(_) if !launcher && !launch::trusted(path) => {
                self.ask_to_run(path, launcher, action, window, cx);
            }
            Err(error) => {
                log::warn!("failed to run {}: {error}", path.display());
                self.error = Some(format!("{}: {error}", path.display()).into());
                cx.notify();
            }
        }
    }

    fn ask_to_run(
        &mut self,
        path: &Path,
        launcher: bool,
        action: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = Question::RunProgram {
            path: path.to_path_buf(),
            launcher,
            action,
        };
        self.ask(question, window, cx);
    }

    /// The selected launcher, if that is all that is selected.
    fn selected_launcher(&self) -> Option<PathBuf> {
        let (path, mime) = self.selected_file()?;
        (mime.essence_str() == launch::LAUNCHER).then_some(path)
    }

    fn run_launcher_action(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.selected_launcher() else {
            return;
        };
        let action = Some(id.to_owned());
        if launch::trusted(&path) {
            self.run_program(&path, true, action, window, cx);
        } else {
            self.ask_to_run(&path, true, action, window, cx);
        }
    }

    /// Lists an opened file under Recents, if those are kept.
    fn remember(&self, path: &Path) {
        if !self.config.show_recents {
            return;
        }
        if let Err(error) = recently_used_xbel::update_recently_used(
            &path.to_path_buf(),
            crate::APP_ID.to_owned(),
            "cosmic-files".to_owned(),
            None,
        ) {
            log::warn!("failed to remember {}: {error:?}", path.display());
        }
    }

    /// Opens what is selected: one folder, or every selected file.
    fn open_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chooser.is_some() {
            self.accept(window, cx);
            return;
        }
        let rows: Vec<Row> = self.browser.selection().cloned().collect();
        match rows.as_slice() {
            [
                Row {
                    is_dir: true,
                    path: Some(path),
                    ..
                },
            ] => self.go_to(Location::Path(path.clone()), window, cx),
            _ => {
                for row in rows.iter().filter(|row| !row.is_dir) {
                    if let Some(path) = &row.path {
                        self.launch(path, &row.mime, window, cx);
                    }
                }
            }
        }
    }

    fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.browser.toggle_hidden();
        let show = self.browser.show_hidden;
        self.config = Config::update(|config| config.tab.show_hidden = show);
        self.refresh(cx);
    }

    fn reveal(&self, index: usize) {
        let line = match self.view {
            View::List => index,
            View::Grid => index / self.columns,
        };
        self.scroll.scroll_to_item(line, ScrollStrategy::Nearest);
    }

    fn move_selection(
        &mut self,
        to: impl FnOnce(&mut Browser) -> Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = to(&mut self.browser) {
            self.reveal(index);
            cx.notify();
        }
    }

    /// The folder new files would go to, if the location is one.
    fn folder(&self) -> Option<PathBuf> {
        match self.browser.location() {
            Location::Path(path)
            | Location::Desktop(path, ..)
            | Location::Network(_, _, Some(path)) => Some(path.clone()),
            _ => None,
        }
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        self.browser
            .selection()
            .filter_map(|row| row.path.clone())
            .collect()
    }

    pub(crate) fn ask(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        if self.question.is_some() {
            self.waiting.push_back(question);
            return;
        }
        let focus = question.focus_handle(&self.dialog_focus, cx);
        window.focus(&focus, cx);
        self.menu.update(cx, |menu, cx| menu.close(cx));
        self.question = Some(question);
        cx.notify();
    }

    fn next_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.question = None;
        match self.waiting.pop_front() {
            Some(question) => self.ask(question, window, cx),
            None => {
                // Back to the name being typed, when there is one.
                let home = self
                    .chooser
                    .as_ref()
                    .and_then(|chooser| chooser.name.as_ref())
                    .map_or_else(|| self.focus.clone(), |input| input.focus_handle(cx));
                window.focus(&home, cx);
            }
        }
        cx.notify();
    }

    /// Closes the question without doing it. An operation that was asking is cancelled.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Question::Replace { request, .. }) = &self.question {
            // A full or closed channel means the operation is no longer waiting.
            let _ = request.tx.try_send(ReplaceResult::Cancel);
        }
        self.next_question(window, cx);
    }

    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = &self.question else {
            return;
        };
        match question {
            Question::Replace { .. } => return,
            Question::SidebarLabel {
                index,
                favorite,
                input,
                ..
            } => {
                let name = input.read(cx).text().trim().to_owned();
                if !name.is_empty() {
                    let (index, favorite) = (*index, favorite.clone());
                    self.config = Config::update(|config| {
                        if let Some(entry) = config.favorites.get_mut(index)
                            && *entry == favorite
                        {
                            *entry = favorite.with_label(&name);
                        }
                    });
                    self.next_question(window, cx);
                }
                return;
            }
            Question::RunAction { action, paths } => {
                action.run(paths);
                self.next_question(window, cx);
                return;
            }
            Question::RunProgram {
                path,
                launcher,
                action,
            } => {
                let (path, launcher, action) = (path.clone(), *launcher, action.clone());
                self.next_question(window, cx);
                if let Err(error) = launch::allow_running(&path) {
                    self.error = Some(format!("{}: {error}", path.display()).into());
                    cx.notify();
                    return;
                }
                self.run_program(&path, launcher, action, window, cx);
                // Its name and its trust have both changed.
                self.refresh(cx);
                return;
            }
            Question::NetworkDrive { input, .. } => {
                let uri = input.read(cx).text().trim().to_owned();
                if !uri.is_empty() {
                    self.next_question(window, cx);
                    self.connect(uri, window, cx);
                }
                return;
            }
            Question::MountAuth {
                message,
                username,
                domain,
                password,
                remember,
                anonymous,
                reply,
                ..
            } => {
                let typed = |input: &Option<Entity<TextInput>>| {
                    input.as_ref().map(|input| input.read(cx).text().to_owned())
                };
                // It fails only if the mount has stopped waiting.
                let _ = reply.try_send(MounterAuth {
                    message: message.clone(),
                    username_opt: typed(username),
                    domain_opt: typed(domain),
                    password_opt: typed(password),
                    remember_opt: *remember,
                    anonymous_opt: *anonymous,
                });
                self.next_question(window, cx);
                return;
            }
            Question::Overwrite(path) => {
                let path = path.clone();
                self.finish_choosing(vec![path], window);
                return;
            }
            _ => {}
        }
        // The disk may have changed since the button was drawn, so this checks again.
        let Ok(operation) = question.operation(cx) else {
            cx.notify();
            return;
        };
        if let Some(operation) = operation {
            self.start(operation, window, cx);
        }
        self.next_question(window, cx);
    }

    pub fn answer(&mut self, result: ReplaceResult, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Question::Replace { request, .. }) = &self.question {
            let _ = request.tx.try_send(result);
            self.next_question(window, cx);
        }
    }

    pub fn toggle_auth(&mut self, which: &str, cx: &mut Context<Self>) {
        if let Some(Question::MountAuth {
            remember,
            anonymous,
            ..
        }) = &mut self.question
        {
            let option = if which == "anonymous" {
                anonymous
            } else {
                remember
            };
            *option = option.map(|on| !on);
            cx.notify();
        }
    }

    pub fn toggle_apply_to_all(&mut self, cx: &mut Context<Self>) {
        if let Some(Question::Replace { all, .. }) = &mut self.question {
            *all = !*all;
            cx.notify();
        }
    }

    fn start(&mut self, operation: Operation, window: &mut Window, cx: &mut Context<Self>) {
        let Some(runner) = &self.runner else {
            self.error = Some(text("failed"));
            cx.notify();
            return;
        };
        let controller = Controller::default();
        let mut events = runner.run(operation.clone(), controller.clone());
        let id = self.next_id;
        self.next_id += 1;
        let idle = self.running.is_empty();
        self.running.push(Running {
            id,
            operation,
            controller,
        });
        self.error = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                let updated = this.update_in(cx, |this, window, cx| match event {
                    Event::Replace(request) => this.replace_asked(request, window, cx),
                    Event::Finished(result) => {
                        this.finished(id, Some(result), window, cx);
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
            // Still listed here means the thread stopped without an answer.
            let _ = this.update_in(cx, |this, window, cx| this.finished(id, None, window, cx));
        })
        .detach();

        if idle {
            // Progress is read from the controllers, which tell nobody when it moves.
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    let busy = this.update(cx, |this, cx| {
                        cx.notify();
                        !this.running.is_empty()
                    });
                    if !matches!(busy, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    fn replace_asked(
        &mut self,
        request: ReplaceRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask(
            Question::Replace {
                request,
                all: false,
            },
            window,
            cx,
        );
    }

    fn finished(
        &mut self,
        id: u64,
        result: Option<Result<OperationSelection, cosmic_files::operation::OperationError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(position) = self.running.iter().position(|running| running.id == id) else {
            return;
        };
        let running = self.running.remove(position);
        match result {
            Some(Ok(selection)) => {
                if !selection.selected.is_empty() {
                    self.browser.select_after_load(selection.selected);
                }
            }
            Some(Err(_)) if running.controller.is_cancelled() => {}
            Some(Err(error)) => match error.kind {
                OperationErrorType::Generic(message) => self.error = Some(message.into()),
                OperationErrorType::PasswordRequired => {
                    if let Operation::Extract { paths, to, .. } = running.operation {
                        let question = Question::password(paths, to, window, cx);
                        self.ask(question, window, cx);
                    }
                }
            },
            None => self.error = Some(text("failed")),
        }
        self.load(window, cx);
    }

    fn new_named(&mut self, naming: Naming, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(folder) = self.folder() {
            let question = Question::name(naming, folder, "", window, cx);
            self.ask(question, window, cx);
        }
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let [from] = &self.selected_paths()[..] else {
            return;
        };
        let (Some(folder), Some(name)) = (from.parent(), from.file_name()) else {
            return;
        };
        // A name that is not UTF-8 cannot be typed back unchanged.
        let name = name.to_string_lossy().into_owned();
        let naming = Naming::Rename { from: from.clone() };
        let question = Question::name(naming, folder.to_path_buf(), &name, window, cx);
        self.ask(question, window, cx);
    }

    fn move_to_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What is in the trash can only be deleted for good.
        if *self.browser.location() == Location::Trash {
            self.delete_permanently(window, cx);
            return;
        }
        let paths = self.selected_paths();
        if !paths.is_empty() {
            self.start(Operation::Delete { paths }, window, cx);
        }
    }

    fn delete_permanently(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = if *self.browser.location() == Location::Trash {
            let items: Vec<_> = self
                .browser
                .selection()
                .filter_map(|row| row.trash.clone())
                .collect();
            (!items.is_empty()).then_some(Question::DeleteFromTrash(items))
        } else {
            let paths = self.selected_paths();
            (!paths.is_empty()).then_some(Question::Delete(paths))
        };
        if let Some(question) = question {
            self.ask(question, window, cx);
        }
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<_> = self
            .browser
            .selection()
            .filter_map(|row| row.trash.clone())
            .collect();
        if !items.is_empty() {
            self.start(Operation::Restore { items }, window, cx);
        }
    }

    fn empty_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cosmic_files::trash_is_empty() {
            self.ask(Question::EmptyTrash, window, cx);
        }
    }

    fn copy(&mut self, cut: bool, cx: &mut Context<Self>) {
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        cx.write_clipboard(ClipboardKind::Standard, clipboard_files(paths, cut));
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(to) = self.folder() else {
            return;
        };
        let item = cx.read_clipboard(ClipboardKind::Standard);
        let Some((paths, cut)) = item.as_ref().and_then(pasted_files) else {
            return;
        };
        if goes_into_itself(&paths, &to) {
            self.fail(text("failed"), cx);
            return;
        }
        if cut {
            // Cut files can be pasted once: after that they are somewhere else.
            cx.write_clipboard(
                ClipboardKind::Standard,
                ClipboardItem::new_string(String::new()),
            );
        }
        self.copy_or_move(paths, to, cut, window, cx);
    }

    pub(crate) fn fail(&mut self, error: SharedString, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    pub(crate) fn copy_or_move(
        &mut self,
        paths: Vec<PathBuf>,
        to: PathBuf,
        cut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let operation = if cut {
            Operation::Move {
                paths,
                to,
                cross_device_copy: false,
            }
        } else {
            Operation::Copy { paths, to }
        };
        self.start(operation, window, cx);
    }

    pub(crate) fn is_choosing(&self) -> bool {
        self.chooser.is_some()
    }

    fn is_desktop(&self) -> bool {
        matches!(self.browser.location(), Location::Desktop(..))
    }

    fn row_step(&self) -> isize {
        // The desktop runs in columns, so down is the next one.
        if self.is_desktop() {
            return 1;
        }
        match self.view {
            View::List => 1,
            View::Grid => self.columns as isize,
        }
    }

    fn step(&mut self, by: isize, extend: bool, cx: &mut Context<Self>) {
        self.move_selection(|browser| browser.step(by, extend), cx);
    }

    /// Left and right mean something only in the grid.
    fn step_across(&mut self, by: isize, extend: bool, cx: &mut Context<Self>) {
        if self.is_desktop() {
            self.step(by * self.columns as isize, extend, cx);
        } else if self.view == View::Grid {
            self.step(by, extend, cx);
        }
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.config = Config::update(|config| config.tab.view = view);
        self.scroll = UniformListScrollHandle::new();
        cx.notify();
    }

    /// The folder a sidebar command is about: the one selected, else the one shown.
    /// A folder on the network comes with the server's URI and name.
    fn sidebar_target(&self) -> Option<(PathBuf, Option<(String, String)>)> {
        let server = |location: &Location| match location {
            Location::Network(uri, name, _) => Some((uri.clone(), name.clone())),
            _ => None,
        };
        let mut selected = self.browser.selection();
        match (selected.next(), selected.next()) {
            (Some(row), None) if row.is_dir => {
                Some((row.path.clone()?, row.network.as_ref().and_then(server)))
            }
            (None, _) => Some((self.folder()?, server(self.browser.location()))),
            _ => None,
        }
    }

    fn toggle_favorite(&mut self, cx: &mut Context<Self>) {
        if let Some((folder, network)) = self.sidebar_target() {
            self.config = Config::update(|config| {
                toggle_favorite(&mut config.favorites, folder, network);
            });
            cx.notify();
        }
    }

    fn open_place_menu(
        &mut self,
        place: Place,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu(position, window, cx);
        self.menu_place = Some(place);
    }

    /// What a right click on a sidebar entry offers.
    fn place_entries(&self, place: &Place) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        if self.has_tabs() {
            entries.push(MenuEntry::new(label("open-in-new-tab"), PlaceOpenTab));
        }
        if self.chooser.is_none() {
            entries.push(MenuEntry::new(label("open-in-new-window"), PlaceOpenWindow));
        }
        if let Some(folder) = place.location.path_opt() {
            let actions = self.action_entries(1, usize::from(folder.is_dir()));
            if !actions.is_empty() {
                entries.push(MenuEntry::Divider);
                entries.extend(actions);
            }
        }
        if matches!(place.location, Location::Path(..)) {
            entries.push(MenuEntry::Divider);
            entries.push(MenuEntry::new(label("show-details"), PlaceProperties));
        }
        if place.favorite.is_some() {
            entries.push(MenuEntry::Divider);
            entries.push(MenuEntry::new(label("change-sidebar-label"), PlaceRename));
            entries.push(MenuEntry::new(label("remove-from-sidebar"), PlaceRemove));
        }
        match place.location {
            Location::Recents => {
                entries.push(MenuEntry::Divider);
                entries.push(MenuEntry::new(label("clear-recents-history"), ClearRecents));
            }
            Location::Trash if !cosmic_files::trash_is_empty() => {
                entries.push(MenuEntry::Divider);
                entries.push(MenuEntry::new(label("empty-trash"), EmptyTrash));
            }
            _ => {}
        }
        entries
    }

    /// The user's own commands that fit this many files and folders.
    fn action_entries(&self, selected: usize, folders: usize) -> Vec<MenuEntry> {
        // A file chooser picks files; it does not run things on them.
        if self.chooser.is_some() {
            return Vec::new();
        }
        self.config
            .context_actions
            .iter()
            .enumerate()
            .filter(|(_, action)| action.matches_selection(selected, folders))
            .map(|(index, action)| MenuEntry::new(action.name.clone(), RunContextAction { index }))
            .collect()
    }

    /// Runs a command on the sidebar entry the menu is for, or on the selection.
    fn run_context_action(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let paths = match &self.menu_place {
            Some(place) => place.location.path_opt().cloned().into_iter().collect(),
            None => self.selected_paths(),
        };
        let Some(action) = self.config.context_actions.get(index).cloned() else {
            return;
        };
        if paths.is_empty() {
            return;
        }
        if action.confirm {
            self.ask(Question::RunAction { action, paths }, window, cx);
        } else {
            action.run(&paths);
        }
    }

    fn open_place_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = &self.menu_place {
            self.open_tab(place.location.clone(), window, cx);
        }
    }

    fn open_place_window(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = &self.menu_place {
            crate::open_window(place.location.clone(), cx);
        }
    }

    fn show_place_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self
            .menu_place
            .as_ref()
            .and_then(|place| place.location.path_opt())
            .cloned();
        if let Some(folder) = folder {
            self.properties_of(folder, "inode/directory", window, cx);
        }
    }

    /// The favorite the menu is for, as it is configured now.
    fn menu_favorite(&self) -> Option<(usize, &Favorite)> {
        let index = self.menu_place.as_ref()?.favorite?;
        Some((index, self.config.favorites.get(index)?))
    }

    fn rename_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((index, favorite)) = self.menu_favorite() {
            let favorite = favorite.clone();
            let question = Question::sidebar_label(index, favorite, window, cx);
            self.ask(question, window, cx);
        }
    }

    fn remove_place(&mut self, cx: &mut Context<Self>) {
        let Some((index, favorite)) = self.menu_favorite() else {
            return;
        };
        let favorite = favorite.clone();
        self.config = Config::update(|config| {
            // Another window may have changed the list since the menu opened.
            if config.favorites.get(index) == Some(&favorite) {
                config.favorites.remove(index);
            }
        });
        cx.notify();
    }

    fn clear_recents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = recently_used_xbel::clear_recently_used() {
            log::warn!("failed to clear the recents history: {error:?}");
            self.fail(text("failed"), cx);
        } else if *self.browser.location() == Location::Recents {
            self.load(window, cx);
        }
    }

    /// The one selected file and its type, if that is what is selected.
    fn selected_file(&self) -> Option<(PathBuf, Mime)> {
        let mut selected = self.browser.selection();
        let (row, None) = (selected.next()?, selected.next()) else {
            return None;
        };
        if row.is_dir {
            return None;
        }
        Some((row.path.clone()?, row.mime.parse().ok()?))
    }

    fn open_with(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, mime)) = self.selected_file() else {
            return;
        };
        let apps: Vec<(String, String)> = self
            .apps
            .get_or_insert_with(MimeAppCache::new)
            .get_apps_for_mime(&mime, true)
            .into_iter()
            .filter(|(app, _)| app.exec.is_some())
            .map(|(app, _)| (app.id.clone(), app.name.clone()))
            .collect();
        let question = Question::OpenWith {
            path,
            mime,
            apps,
            always: false,
        };
        self.ask(question, window, cx);
    }

    pub fn open_with_app(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Question::OpenWith {
            path, mime, always, ..
        }) = &self.question
        else {
            return;
        };
        let (path, mime, always) = (path.clone(), mime.clone(), *always);
        let Some(apps) = &mut self.apps else {
            return;
        };
        let commands = apps
            .apps()
            .iter()
            .find(|app| app.id == id)
            .and_then(|app| app.command(&[&path]));
        if always {
            apps.set_default(mime, id.to_owned());
        }
        self.next_question(window, cx);
        for mut command in commands.into_iter().flatten() {
            match cosmic_files::spawn_detached::spawn_detached(&mut command) {
                Ok(()) => self.remember(&path),
                Err(error) => {
                    self.error = Some(format!("{}: {error}", path.display()).into());
                }
            }
        }
    }

    fn compress(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.selected_paths();
        let Some(first) = paths.first() else {
            return;
        };
        let (Some(folder), Some(stem)) = (first.parent(), first.file_stem()) else {
            return;
        };
        let (folder, stem) = (folder.to_path_buf(), stem.to_string_lossy().into_owned());
        let question = Question::compress(paths.to_vec(), folder, &stem, window, cx);
        self.ask(question, window, cx);
    }

    pub fn set_archive_type(&mut self, to: ArchiveType, cx: &mut Context<Self>) {
        if let Some(Question::Compress { kind, .. }) = &mut self.question {
            *kind = to;
            cx.notify();
        }
    }

    /// Whether everything selected is an archive that can be unpacked.
    fn only_archives_selected(&self) -> bool {
        self.browser.selection().next().is_some()
            && self
                .browser
                .selection()
                .all(|row| !row.is_dir && SUPPORTED_ARCHIVE_TYPES.contains(&row.mime.as_str()))
    }

    fn extract_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.only_archives_selected() {
            return;
        }
        let paths = self.selected_paths();
        let Some(to) = paths.first().and_then(|path| path.parent()) else {
            return;
        };
        let operation = Operation::Extract {
            to: to.to_path_buf(),
            paths: paths.to_vec().into_boxed_slice(),
            password: None,
        };
        self.start(operation, window, cx);
    }

    /// Asks where, then extracts the selected archives there.
    fn extract_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.only_archives_selected() {
            return;
        }
        let paths: Box<[PathBuf]> = self.selected_paths().to_vec().into_boxed_slice();
        let mut settings = ChooserSettings::new(DialogKind::OpenFolder);
        settings.folder = self.folder();
        settings.title = Some(text("extract-to-title").to_string());
        settings.accept_label = Some(text("extract-here").to_string());
        let answer = chooser::open(settings, cx);
        cx.spawn_in(window, async move |this, cx| {
            // It fails when the chooser is cancelled.
            let Ok(selection) = answer.await else {
                return;
            };
            let Some(to) = selection.paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let operation = Operation::Extract {
                    to,
                    paths,
                    password: None,
                };
                this.start(operation, window, cx);
            });
        })
        .detach();
    }

    /// Gives one of owner, group and other new permissions on the item shown.
    pub fn set_permissions(
        &mut self,
        shift: u32,
        bits: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Question::Properties(shown)) = &mut self.question else {
            return;
        };
        let Some(mode) = shown.mode else {
            return;
        };
        let mode = with_permission(mode, shift, bits);
        shown.mode = Some(mode);
        let path = shown.path.clone();
        self.start(Operation::SetPermissions { path, mode }, window, cx);
    }

    /// The panel for the one selected item, or for the folder shown.
    fn show_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut selected = self.browser.selection();
        let target = match (selected.next(), selected.next()) {
            (Some(row), None) => row.path.clone().map(|path| (path, row.mime.clone())),
            (None, _) => self
                .folder()
                .map(|path| (path, "inode/directory".to_owned())),
            _ => None,
        };
        drop(selected);
        if let Some((path, mime)) = target {
            self.properties_of(path, &mime, window, cx);
        }
    }

    fn properties_of(
        &mut self,
        path: PathBuf,
        mime: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let properties = match Properties::read(&path, mime) {
            Ok(properties) => properties,
            Err(error) => {
                self.error = Some(format!("{}: {error}", path.display()).into());
                cx.notify();
                return;
            }
        };
        if path.is_dir() && !path.is_symlink() {
            let cancel = properties.cancel_flag();
            let flag = cancel.clone();
            cx.spawn(async move |this, cx| {
                let size = cx
                    .background_executor()
                    .spawn(async move { folder_size(path, &flag) })
                    .await;
                let Some(size) = size else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    let waiting = this.waiting.iter_mut();
                    for question in this.question.iter_mut().chain(waiting) {
                        if let Question::Properties(shown) = question
                            && Arc::ptr_eq(&shown.cancel_flag(), &cancel)
                        {
                            shown.size = size_line(size);
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }
        self.ask(Question::Properties(properties), window, cx);
    }

    pub fn toggle_always(&mut self, cx: &mut Context<Self>) {
        if let Some(Question::OpenWith { always, .. }) = &mut self.question {
            *always = !*always;
            cx.notify();
        }
    }

    /// Makes pictures for the listed files that can have one, one at a time.
    fn make_thumbnails(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<(PathBuf, Option<SystemTime>, String)> = self
            .browser
            .all()
            .iter()
            .filter(|row| !row.is_dir && wants_thumbnail(&row.mime) && self.pictures.is_stale(row))
            .filter_map(|row| Some((row.path.clone()?, row.modified, row.mime.clone())))
            .collect();
        self.thumbnails = (!wanted.is_empty()).then(|| {
            cx.spawn(async move |this, cx| {
                for (path, modified, mime) in wanted {
                    let source = path.clone();
                    let made = cx
                        .background_executor()
                        .spawn(async move { thumbnail(&source, &mime) })
                        .await;
                    let updated = this.update(cx, |this, cx| {
                        Arc::make_mut(&mut this.pictures).insert(path, modified, made);
                        cx.notify();
                    });
                    if updated.is_err() {
                        break;
                    }
                }
            })
        });
    }

    pub(crate) fn open_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.menu_place = None;
        self.menu
            .update(cx, |menu, cx| menu.open_at(position, window, cx));
        cx.notify();
    }

    pub(crate) fn menu_entries(&self) -> Vec<MenuEntry> {
        if let Some(place) = &self.menu_place {
            return self.place_entries(place);
        }
        let count = self.browser.selected_count();
        let mut entries = Vec::new();
        if *self.browser.location() == Location::Trash {
            if count > 0 {
                entries.push(MenuEntry::new(
                    label("restore-from-trash"),
                    RestoreFromTrash,
                ));
                entries.push(MenuEntry::new(
                    label("delete-permanently"),
                    DeletePermanently,
                ));
                entries.push(MenuEntry::Divider);
            }
            entries.push(MenuEntry::new(label("empty-trash"), EmptyTrash));
            return entries;
        }
        if count > 0 {
            entries.push(MenuEntry::new(label("open"), Open));
            // A file chooser picks files; it does not launch them.
            if self.chooser.is_none()
                && let Some(path) = self.selected_launcher()
            {
                entries.extend(
                    launch::actions(&path)
                        .into_iter()
                        .map(|(id, name)| MenuEntry::new(name, RunLauncherAction { id })),
                );
            }
            if self.only_archives_selected() {
                entries.push(MenuEntry::new(label("extract-here"), ExtractHere));
                entries.push(MenuEntry::new(label("extract-to"), ExtractTo));
            }
            if self.has_tabs()
                && self.browser.selected_count() == 1
                && self
                    .browser
                    .selection()
                    .any(|row| row.is_dir && (row.path.is_some() || row.network.is_some()))
            {
                entries.push(MenuEntry::new(label("open-in-new-tab"), OpenInNewTab));
            }
            if self.chooser.is_none() && self.selected_file().is_some() {
                entries.push(MenuEntry::new(label("open-with"), OpenWith));
            }
            entries.push(MenuEntry::Divider);
            entries.push(MenuEntry::new(label("cut"), CutFiles));
            entries.push(MenuEntry::new(label("copy"), CopyFiles));
        }
        if self.folder().is_some() {
            entries.push(MenuEntry::new(label("paste"), PasteFiles));
        }
        if count == 1 {
            entries.push(MenuEntry::new(label("rename"), Rename));
        }
        if count > 0 {
            entries.push(MenuEntry::new(label("move-to-trash"), MoveToTrash));
            entries.push(MenuEntry::new(
                label("delete-permanently"),
                DeletePermanently,
            ));
        }
        if count > 0 {
            let folders = self.browser.selection().filter(|row| row.is_dir).count();
            let actions = self.action_entries(count, folders);
            if !actions.is_empty() {
                entries.push(MenuEntry::Divider);
                entries.extend(actions);
            }
        }
        entries.push(MenuEntry::Divider);
        if self.folder().is_some() {
            entries.push(MenuEntry::new(label("new-folder"), NewFolder));
            entries.push(MenuEntry::new(label("new-file"), NewFile));
        }
        if count > 0 {
            entries.push(MenuEntry::new(label("compress"), Compress));
        }
        if count <= 1 {
            entries.push(MenuEntry::new(label("show-details"), ShowProperties));
        }
        if let Some((target, _)) = self.sidebar_target() {
            let id = if is_favorite(&self.config, &target) {
                "remove-from-sidebar"
            } else {
                "add-to-sidebar"
            };
            entries.push(MenuEntry::new(label(id), ToggleFavorite));
        }
        entries.push(MenuEntry::Divider);
        // The desktop has only the one arrangement.
        if !self.is_desktop() {
            entries.push(
                MenuEntry::new(label("list-view"), ListView).checked(self.view == View::List),
            );
            entries.push(
                MenuEntry::new(label("grid-view"), GridView).checked(self.view == View::Grid),
            );
        }
        if self.has_tabs() {
            entries.push(MenuEntry::new(label("new-tab"), NewTab));
        }
        entries.push(MenuEntry::new(label("select-all"), SelectAll));
        entries.push(
            MenuEntry::new(label("show-hidden-files"), ToggleHidden)
                .checked(self.browser.show_hidden),
        );
        entries
    }

    /// A left click on a row or tile.
    pub(crate) fn clicked(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let held = window.modifiers();
        self.browser.click(row, held.secondary(cx), held.shift);
        self.name_from(row, cx);
        cx.notify();
        if self.opens_on_one_click() && !held.secondary(cx) && !held.shift {
            self.open(row, window, cx);
        }
    }

    fn opens_on_one_click(&self) -> bool {
        self.config.tab.single_click && self.chooser.is_none() && !self.is_desktop()
    }

    /// A double click on a row or tile.
    pub(crate) fn activated(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        // The first click has opened it: the row is now something else's.
        if !self.opens_on_one_click() {
            self.open(row, window, cx);
        }
    }

    pub(crate) fn sidebar_width(&self) -> f32 {
        let panel = if self.settings_open {
            crate::settings::WIDTH
        } else {
            0.0
        };
        // The content's right padding is taken too.
        SIDEBAR + 8.0 + panel
    }

    fn name_from(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(input) = self.chooser.as_ref().and_then(|c| c.name.clone()) else {
            return;
        };
        if let Some(row) = self.browser.row(row).filter(|row| !row.is_dir) {
            let name = row.name.clone();
            input.update(cx, |input, cx| input.set_text(&name, cx));
        }
    }

    fn window_title(&self) -> SharedString {
        match &self.chooser {
            Some(chooser) => chooser
                .settings
                .title
                .as_deref()
                .map_or_else(|| chooser.kind.title(), plain_label)
                .into(),
            None => title(self.browser.location()),
        }
    }

    fn chooser_bar(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let chooser = self.chooser.as_ref()?;
        let settings = &chooser.settings;
        let choices = settings.choices.iter().enumerate().map(|(index, choice)| {
            let change = cx.listener(move |files, _, _, cx| files.change_choice(index, cx));
            match choice {
                DialogChoice::CheckBox { label, value, .. } => div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(switch(("choice", index), *value, cx).on_click(change))
                    .child(plain_label(label))
                    .into_any_element(),
                DialogChoice::ComboBox {
                    label,
                    options,
                    selected,
                    ..
                } => {
                    let chosen = selected
                        .and_then(|i| options.get(i))
                        .map_or("\u{2014}", |option| option.label.as_str());
                    Button::new(
                        ("choice", index),
                        format!("{}: {chosen}", plain_label(label)),
                    )
                    .tab_index(0)
                    .on_click(change)
                    .into_any_element()
                }
            }
        });
        let filter = settings
            .filter
            .and_then(|i| settings.filters.get(i))
            .map(|filter| filter.label.clone())
            .filter(|_| !chooser.kind.is_dir())
            .map(|label| {
                Button::new("filter", label)
                    .tab_index(0)
                    .on_click(cx.listener(|files, _, _, cx| files.cycle_filter(cx)))
            });
        let accept = settings
            .accept_label
            .as_deref()
            .map_or_else(|| chooser.kind.accept_label(), plain_label);
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(8.0))
                .p(px(8.0))
                .children(chooser.name.clone())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .children(choices)
                        .child(div().flex_1())
                        .children(filter)
                        .child(
                            Button::new("chooser-cancel", text("cancel"))
                                .tab_index(0)
                                .on_click(|_, window, _| window.remove_window()),
                        )
                        .child(
                            Button::new("chooser-accept", accept)
                                .kind(ButtonKind::Suggested)
                                .tab_index(0)
                                .disabled(self.outcome(cx) == Outcome::Nothing)
                                .on_click(
                                    cx.listener(|files, _, window, cx| files.accept(window, cx)),
                                ),
                        ),
                ),
        )
    }

    fn table(&self, cx: &mut Context<Self>) -> Table {
        let searching = !self.search_term(cx).is_empty();
        let mut columns = vec![
            Column::icon("", 40.0),
            Column::fill(text("name")),
            Column {
                numeric: false,
                ..Column::number(text("modified"), 200.0)
            },
            Column::number(text("size"), 100.0),
        ];
        if searching {
            columns.push(Column::text(text("location"), 220.0));
        }
        let cells = self.shown.clone();
        let icons = self.shown.clone();
        let this = cx.entity();
        let select = this.clone();
        let activate = this.clone();
        let menu = this.clone();
        let marked: std::collections::HashSet<usize> = (0..self.shown.len())
            .filter(|&i| self.browser.is_selected(i))
            .collect();
        let pictures = self.pictures.clone();
        // A file chooser only picks, so nothing is dragged in one.
        let drag = self.chooser.is_none().then(|| {
            (
                self.shown.clone(),
                marked.clone(),
                self.selection.clone(),
                cx.weak_entity(),
            )
        });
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
                    FOLDER => row.folder.clone().into(),
                    _ => row.shown().to_owned().into(),
                }
            },
        )
        .icon(move |row| {
            let row = icons.get(row)?;
            pictures.get(row).or_else(|| row.icon.clone())
        })
        .highlight(move |row| marked.contains(&row))
        .decorate_row(move |index, element| {
            let Some((rows, marked, selection, files)) = &drag else {
                return element;
            };
            match rows.get(index) {
                Some(row) => dnd::wire(element, row, marked.contains(&index), selection, files),
                None => element,
            }
        })
        .track_scroll(&self.scroll)
        .on_select(move |row, window, cx| {
            select.update(cx, |files, cx| files.clicked(row, window, cx));
        })
        .on_context(move |row, position, window, cx| {
            menu.update(cx, |files, cx| {
                files.browser.click_for_menu(row);
                files.open_menu(position, window, cx);
            });
        })
        .on_activate(move |row, window, cx| {
            activate.update(cx, |files, cx| files.activated(row, window, cx));
        })
        .on_sort(move |sort, _, cx| {
            this.update(cx, |files, cx| {
                // The icon column has nothing to sort by.
                if sort.column != 0 && sort.column != FOLDER {
                    files.browser.set_sort(sort);
                    files.refresh(cx);
                }
            });
        })
    }
}

impl Files {
    /// Running operations and the last failure.
    pub(crate) fn status(&self, cx: &mut Context<Self>) -> gpui::Div {
        let operations = self.running.iter().map(|running| {
            let controller = running.controller.clone();
            let ratio = controller.progress();
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(caption(
                            running.operation.pending_text(ratio, controller.state()),
                        ))
                        .child(progress_bar(ratio, cx)),
                )
                .child(
                    Button::new(("cancel-operation", running.id as usize), text("cancel"))
                        .tab_index(0)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            controller.cancel();
                            cx.notify();
                        })),
                )
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.0))
            .px(px(8.0))
            .children(operations)
            .children(self.error.clone().map(|error| div().child(error)))
    }
}

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.selection = Dragged(
            self.browser
                .selection()
                .filter_map(|row| Some((row.path.clone()?, row.is_dir)))
                .collect(),
        );
        if self.is_desktop() {
            return self.render_desktop(window, cx);
        }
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
                icon_button("search", "system-search-symbolic", "\u{1f50d}", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.find(window, cx))),
            )
            .child(
                icon_button("hidden", "view-reveal-symbolic", ".*", cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.toggle_hidden(cx);
                    },
                )),
            )
            .child(
                icon_button("reload", "view-refresh-symbolic", "⟳", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
            )
            .when(self.chooser.is_none(), |tools| {
                tools.child(
                    icon_button("settings", "preferences-system-symbolic", "\u{2699}", cx)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_settings(window, cx);
                        })),
                )
            });

        let mut sidebar = Vec::new();
        let entries = places(&self.config, !MOUNTERS.is_empty());
        for (index, entry) in entries.into_iter().enumerate() {
            let place = entry.location.clone();
            let item = NavItem::new(("place", index), entry.label.clone())
                .active(place == location)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.go_to(place.clone(), window, cx)),
                );
            let folder = match &entry.location {
                Location::Path(path) if self.chooser.is_none() => Some(path.clone()),
                _ => None,
            };
            let item = div()
                .id(("place-drop", index))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        this.open_place_menu(entry.clone(), event.position, window, cx);
                    }),
                )
                .child(item);
            sidebar.push(match folder {
                Some(folder) => dnd::target(item, folder, cx.weak_entity()),
                None => item,
            });
        }

        let drives = self.drive_rows(cx);

        let content = if !self.shown.is_empty() {
            match self.view {
                View::List => self.table(cx).into_any_element(),
                View::Grid => self.grid(window, cx),
            }
        } else {
            div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(if self.browser.loading {
                    SharedString::from("\u{2026}")
                } else {
                    text("empty-folder")
                })
                .into_any_element()
        };

        let status = self.status(cx);

        let browser = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .key_context(CONTEXT)
            .track_focus(&self.focus);
        let browser = self
            .actions(browser, cx)
            .on_key_down(cx.listener(Self::typed))
            .child(header_bar(
                self.window_title(),
                navigation,
                tools,
                window,
                cx,
            ))
            .children(
                self.search
                    .as_ref()
                    .map(|search| div().px(px(8.0)).pb(px(8.0)).child(search.input.clone())),
            )
            .children(
                self.location_bar
                    .as_ref()
                    .map(|bar| div().px(px(8.0)).pb(px(8.0)).child(bar.input.clone())),
            )
            .children(self.tab_bar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(SIDEBAR))
                            .flex_shrink_0()
                            .p(px(8.0))
                            .child(scroll(
                                "places",
                                div().flex().flex_col().children(sidebar).children(drives),
                            )),
                    )
                    .child(
                        div()
                            .id("content")
                            .flex_1()
                            .min_w_0()
                            .pr(px(8.0))
                            // Files from elsewhere land in the folder shown.
                            .when_some(
                                self.folder().filter(|_| self.chooser.is_none()),
                                |content, folder| {
                                    let this = cx.weak_entity();
                                    content.on_drop(move |dropped: &ExternalPaths, window, cx| {
                                        let paths = dropped.paths().to_vec();
                                        let _ = this.update(cx, |files, cx| {
                                            files.transfer(
                                                paths,
                                                folder.clone(),
                                                false,
                                                window,
                                                cx,
                                            );
                                        });
                                    })
                                },
                            )
                            // Rows stop their own presses, so this is the empty space.
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(|files, event: &gpui::MouseDownEvent, window, cx| {
                                    files.browser.deselect();
                                    files.open_menu(event.position, window, cx);
                                }),
                            )
                            .child(content),
                    )
                    .children(self.settings_panel(cx)),
            )
            .child(status)
            .children(self.chooser_bar(cx));

        let dialog = self
            .question
            .as_ref()
            .map(|question| question.render(&self.dialog_focus, cx));

        window_frame(cx)
            .child(browser)
            .children(context_menu(&self.menu, self.menu_entries(), window, cx))
            .children(dialog)
            .children(resize_edges(window))
            .into_any_element()
    }
}

impl Files {
    /// The keyboard and menu commands. None of them act while a question is open.
    pub(crate) fn actions(&self, div: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        macro_rules! on {
            ($div:expr, $action:ty, $run:expr) => {
                $div.on_action(cx.listener(|files, _: &$action, window, cx| {
                    if files.question.is_none() {
                        let run: fn(&mut Files, &mut Window, &mut Context<Files>) = $run;
                        run(files, window, cx);
                    }
                }))
            };
        }
        let div = on!(div, SelectNext, |f, _, cx| f.step(f.row_step(), false, cx));
        let div = on!(div, SelectPrevious, |f, _, cx| f.step(
            -f.row_step(),
            false,
            cx
        ));
        let div = on!(div, SelectRight, |f, _, cx| f.step_across(1, false, cx));
        let div = on!(div, SelectLeft, |f, _, cx| f.step_across(-1, false, cx));
        let div = on!(div, ExtendRight, |f, _, cx| f.step_across(1, true, cx));
        let div = on!(div, ExtendLeft, |f, _, cx| f.step_across(-1, true, cx));
        let div = on!(div, SelectFirst, |f, _, cx| f
            .move_selection(|b| b.select_first(false), cx));
        let div = on!(div, SelectLast, |f, _, cx| f
            .move_selection(|b| b.select_last(false), cx));
        let div = on!(div, ExtendNext, |f, _, cx| f.step(f.row_step(), true, cx));
        let div = on!(div, ExtendPrevious, |f, _, cx| f.step(
            -f.row_step(),
            true,
            cx
        ));
        let div = on!(div, ExtendFirst, |f, _, cx| f
            .move_selection(|b| b.select_first(true), cx));
        let div = on!(div, ExtendLast, |f, _, cx| f
            .move_selection(|b| b.select_last(true), cx));
        let div = on!(div, SelectAll, |f, _, cx| {
            f.browser.select_all();
            cx.notify();
        });
        // Escape closes an open menu before it touches the selection.
        let div = on!(div, Deselect, |f, window, cx| {
            if f.menu.read(cx).is_open() {
                f.menu.update(cx, |menu, cx| menu.close(cx));
            } else if f.location_bar.take().is_some() {
                window.focus(&f.focus, cx);
            } else if f.search.is_some() {
                f.close_search(window, cx);
            } else {
                f.browser.deselect();
            }
            cx.notify();
        });
        let div = on!(div, Open, |f, window, cx| f.open_selection(window, cx));
        let div = on!(div, Parent, |f, window, cx| f.parent(window, cx));
        let div = on!(div, Back, |f, window, cx| f.back(window, cx));
        let div = on!(div, Forward, |f, window, cx| f.forward(window, cx));
        let div = on!(div, Reload, |f, window, cx| f.load(window, cx));
        let div = on!(div, ToggleHidden, |f, _, cx| {
            f.toggle_hidden(cx);
        });
        let div = on!(div, NewFolder, |f, window, cx| f.new_named(
            Naming::NewFolder,
            window,
            cx
        ));
        let div = on!(div, NewFile, |f, window, cx| f.new_named(
            Naming::NewFile,
            window,
            cx
        ));
        let div = on!(div, Rename, |f, window, cx| f.rename(window, cx));
        let div = on!(div, MoveToTrash, |f, window, cx| f
            .move_to_trash(window, cx));
        let div = on!(div, DeletePermanently, |f, window, cx| f
            .delete_permanently(window, cx));
        let div = on!(div, CopyFiles, |f, _, cx| f.copy(false, cx));
        let div = on!(div, CutFiles, |f, _, cx| f.copy(true, cx));
        let div = on!(div, PasteFiles, |f, window, cx| f.paste(window, cx));
        let div = on!(div, RestoreFromTrash, |f, window, cx| f.restore(window, cx));
        let div = on!(div, Find, |f, window, cx| f.find(window, cx));
        let div = on!(div, ToggleSettings, |f, window, cx| f
            .toggle_settings(window, cx));
        let div = on!(div, EditLocation, |f, window, cx| {
            let address = match f.browser.location() {
                Location::Network(uri, ..) => Some(uri.clone()),
                _ => f
                    .folder()
                    .map(|folder| folder.to_string_lossy().into_owned()),
            };
            if let Some(address) = address {
                f.edit_location(address, window, cx);
            }
        });
        let div = on!(div, ListView, |f, _, cx| f.set_view(View::List, cx));
        let div = on!(div, GridView, |f, _, cx| f.set_view(View::Grid, cx));
        let div = on!(div, OpenWith, |f, window, cx| f.open_with(window, cx));
        let div = on!(div, ToggleFavorite, |f, _, cx| f.toggle_favorite(cx));
        let div = on!(div, Compress, |f, window, cx| f.compress(window, cx));
        let div = on!(div, ExtractHere, |f, window, cx| f.extract_here(window, cx));
        let div = on!(div, ExtractTo, |f, window, cx| f.extract_to(window, cx));
        let div = on!(div, ShowProperties, |f, window, cx| f
            .show_properties(window, cx));
        let div = on!(div, NewTab, |f, window, cx| {
            let location = f.browser.location().clone();
            f.open_tab(location, window, cx);
        });
        let div = on!(div, CloseTab, |f, window, cx| f.close_tab(
            f.tabs.active(),
            window,
            cx
        ));
        let div = on!(div, NextTab, |f, window, cx| f.switch_tab(
            (f.tabs.active() + 1) % f.tabs.count(),
            window,
            cx
        ));
        let div = on!(div, PreviousTab, |f, window, cx| f.switch_tab(
            (f.tabs.active() + f.tabs.count() - 1) % f.tabs.count(),
            window,
            cx
        ));
        let div = on!(div, OpenInNewTab, |f, window, cx| {
            let folder = f.browser.selection().find(|row| row.is_dir);
            let location = folder.and_then(|row| {
                row.network
                    .clone()
                    .or_else(|| row.path.clone().map(Location::Path))
            });
            if let Some(location) = location {
                f.open_tab(location, window, cx);
            }
        });
        let div = on!(div, PlaceOpenTab, |f, window, cx| f
            .open_place_tab(window, cx));
        let div = on!(div, PlaceOpenWindow, |f, _, cx| f.open_place_window(cx));
        let div = on!(div, PlaceProperties, |f, window, cx| f
            .show_place_properties(window, cx));
        let div = on!(div, PlaceRename, |f, window, cx| f.rename_place(window, cx));
        let div = on!(div, PlaceRemove, |f, _, cx| f.remove_place(cx));
        let div = on!(div, ClearRecents, |f, window, cx| f
            .clear_recents(window, cx));
        let div = div.on_action(cx.listener(|f, action: &RunContextAction, window, cx| {
            f.run_context_action(action.index, window, cx);
        }));
        let div = div.on_action(cx.listener(|f, action: &RunLauncherAction, window, cx| {
            f.run_launcher_action(&action.id, window, cx);
        }));
        on!(div, EmptyTrash, |f, window, cx| f.empty_trash(window, cx))
    }
}

impl Files {
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browser.back() {
            self.navigated(window, cx);
        }
    }

    fn forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browser.forward() {
            self.navigated(window, cx);
        }
    }

    fn parent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.browser.parent() {
            self.go_to(parent, window, cx);
        }
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;

    #[test]
    fn copied_and_cut_files_are_told_apart_from_text() {
        let paths = vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")];
        for cut in [false, true] {
            let item = clipboard_files(paths.clone(), cut);
            assert_eq!(pasted_files(&item), Some((paths.clone(), cut)));
            assert_eq!(item.text().unwrap(), "/tmp/a\n/tmp/b");
        }
        let text = ClipboardItem::new_string("/tmp/a".into());
        assert_eq!(pasted_files(&text), None);
    }
}

#[cfg(test)]
mod typed_path_tests {
    use super::*;

    #[test]
    fn typed_paths_start_at_home_or_the_folder_shown() {
        let at = |typed: &str| {
            typed_path(
                typed,
                Some(PathBuf::from("/home/me")),
                Some(PathBuf::from("/tmp")),
            )
        };
        assert_eq!(at("/etc"), Some(PathBuf::from("/etc")));
        assert_eq!(at("~"), Some(PathBuf::from("/home/me")));
        assert_eq!(at("~/Music"), Some(PathBuf::from("/home/me/Music")));
        assert_eq!(at("x"), Some(PathBuf::from("/tmp/x")));
        assert_eq!(at(""), None);
    }
}
