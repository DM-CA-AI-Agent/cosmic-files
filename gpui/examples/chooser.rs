// SPDX-License-Identifier: GPL-3.0-only

//! Opens a file chooser and prints the answer: `chooser [open|save|folder|multiple] [folder]`.

use cosmic_files_gpui::{
    DialogChoice, DialogFilter, DialogFilterPattern, DialogKind,
    chooser::{self, ChooserSettings},
};
use cosmic_gpui::{CosmicTheme, Mode};
use gpui::{App, QuitMode};

fn main() {
    let mut args = std::env::args().skip(1);
    let kind = match args.next().as_deref() {
        Some("save") => DialogKind::SaveFile {
            filename: "untitled.txt".into(),
        },
        Some("folder") => DialogKind::OpenFolder,
        Some("multiple") => DialogKind::OpenMultipleFiles,
        _ => DialogKind::OpenFile,
    };
    let folder = args.next().map(Into::into);
    // The chooser is the only window here, and the answer is still to be read
    // when it closes.
    let app = gpui_platform::application().with_quit_mode(QuitMode::Explicit);
    app.run(move |cx: &mut App| {
        CosmicTheme::set_mode(Mode::System, cx);
        cosmic_files_gpui::init(cx);
        let mut settings = ChooserSettings::new(kind);
        settings.folder = folder;
        settings.filters = vec![
            DialogFilter {
                label: "Text files".into(),
                patterns: vec![DialogFilterPattern::Mime("text/*".into())],
            },
            DialogFilter {
                label: "All files".into(),
                patterns: vec![DialogFilterPattern::Glob("*".into())],
            },
        ];
        settings.filter = Some(0);
        settings.choices = vec![DialogChoice::CheckBox {
            id: "read-only".into(),
            label: "Open _read-only".into(),
            value: false,
        }];
        let answer = chooser::open(settings, cx);
        cx.spawn(async move |cx| {
            match answer.await {
                Ok(selection) => println!("{selection:?}"),
                Err(_) => println!("cancelled"),
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
        cx.activate(true);
    });
}
