// SPDX-License-Identifier: GPL-3.0-only

//! Starting programs and launchers (`.desktop` files).
//!
//! A launcher names itself and says what to run, so a downloaded one could pose
//! as a document. It is trusted, shown by its own name and run without asking,
//! only when it has been marked executable or installed with the system.

use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

use cosmic_files::{mime_app::exec_to_command, spawn_detached::spawn_detached};
use freedesktop_desktop_entry::{DesktopEntry, get_languages_from_env};

pub const LAUNCHER: &str = "application/x-desktop";

/// Whether opening this type runs it.
pub fn is_program(mime: &str) -> bool {
    matches!(
        mime,
        LAUNCHER | "application/x-executable" | "application/vnd.appimage"
    )
}

pub fn trusted(path: &Path) -> bool {
    let dirs = xdg::BaseDirectories::new();
    let installed = dirs
        .get_data_dirs()
        .into_iter()
        .chain(dirs.get_data_home())
        .map(|dir| dir.join("applications"));
    let mode = fs::metadata(path).map(|metadata| metadata.permissions().mode());
    trusts(path, mode.ok(), installed)
}

fn trusts(path: &Path, mode: Option<u32>, installed: impl IntoIterator<Item = PathBuf>) -> bool {
    mode.is_some_and(|mode| mode & 0o111 != 0)
        || installed.into_iter().any(|dir| path.starts_with(dir))
}

/// Lets whoever may read the file run it as well.
pub fn allow_running(path: &Path) -> io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    let mode = permissions.mode();
    permissions.set_mode(mode | ((mode & 0o444) >> 2));
    fs::set_permissions(path, permissions)
}

fn entry(path: &Path) -> Result<DesktopEntry, String> {
    let locales = get_languages_from_env();
    DesktopEntry::from_path(path, Some(&locales)).map_err(|error| error.to_string())
}

/// The ids and names of the extra things a launcher offers to do.
pub fn actions(path: &Path) -> Vec<(String, String)> {
    let Ok(entry) = entry(path) else {
        return Vec::new();
    };
    let locales = get_languages_from_env();
    entry
        .actions()
        .unwrap_or_default()
        .into_iter()
        .filter(|id| !id.is_empty())
        .filter_map(|id| {
            let name = entry.action_name(id, &locales)?.into_owned();
            Some((id.to_owned(), name))
        })
        .collect()
}

/// What a launcher runs, for itself or for one of its actions.
fn commands(path: &Path, action: Option<&str>) -> Result<Vec<Command>, String> {
    let entry = entry(path)?;
    let locales = get_languages_from_env();
    let exec = match action {
        Some(action) => entry.action_exec(action),
        None => entry.exec(),
    }
    .ok_or("missing Exec")?;
    let name = entry.name(&locales).unwrap_or_default();
    let mut commands =
        exec_to_command(exec, &name, Some(path), &[] as &[&str; 0]).ok_or("invalid Exec")?;
    if let Some(folder) = entry.desktop_entry("Path") {
        for command in &mut commands {
            command.current_dir(folder);
        }
    }
    Ok(commands)
}

/// Runs a launcher, or else the program itself.
pub fn run(path: &Path, launcher: bool, action: Option<&str>) -> Result<(), String> {
    let commands = if launcher {
        commands(path, action)?
    } else {
        vec![Command::new(path)]
    };
    for mut command in commands {
        spawn_detached(&mut command).map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_executable_or_installed_launchers_are_trusted() {
        let installed = [PathBuf::from("/usr/share/applications")];
        let download = Path::new("/home/a/Downloads/invoice.pdf.desktop");
        assert!(!trusts(download, Some(0o100644), installed.clone()));
        assert!(trusts(download, Some(0o100755), installed.clone()));
        let system = Path::new("/usr/share/applications/app.desktop");
        assert!(trusts(system, Some(0o100644), installed));
    }

    #[test]
    fn running_is_allowed_to_those_who_may_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("program");
        fs::write(&file, "").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        allow_running(&file).unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }

    #[test]
    fn a_launcher_gives_its_commands_and_actions() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.desktop");
        fs::write(
            &file,
            "[Desktop Entry]\nType=Application\nName=A\nExec=a --open %f\nPath=/tmp\n\
             Actions=new;\n\n[Desktop Action new]\nName=New window\nExec=a --new\n",
        )
        .unwrap();
        assert_eq!(
            actions(&file),
            [("new".to_owned(), "New window".to_owned())]
        );
        let main = commands(&file, None).unwrap();
        assert_eq!(main[0].get_program(), "a");
        assert_eq!(main[0].get_args().collect::<Vec<_>>(), ["--open"]);
        assert_eq!(main[0].get_current_dir(), Some(Path::new("/tmp")));
        let new = commands(&file, Some("new")).unwrap();
        assert_eq!(new[0].get_args().collect::<Vec<_>>(), ["--new"]);
    }
}
