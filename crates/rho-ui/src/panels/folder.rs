//! The panels folder on this machine: `panels` beside the settings file,
//! with a folder for each panel that holds its `panel.json` and `view.tsx`.

use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    process::Command,
};

use gpui_kit::App;
use rho_ui_core::{
    panel::{PanelConfig, PanelFolder},
    platform::{self, AppDir},
};

use serde::Deserialize as _;
use serde_json::{Map, Value};

use super::{editor, Panels};

/// The folder's name in the config folder.
pub(crate) const NAME: &str = "panels";

/// The version of the components a panel can be made for.
const COMPONENTS: u64 = 1;

/// Where the panels are, if there is a config folder.
pub(crate) fn path() -> Option<PathBuf> {
    Some(platform::app_dir(AppDir::Config)?.join(NAME))
}

/// Shows the panels as they are now.
pub(super) fn reload(cx: &mut App) {
    if let Some(panels) = path() {
        show(&panels, cx);
    }
}

/// Shows the panels in `panels` as they are now.
pub(super) fn show(panels: &Path, cx: &mut App) {
    // What can't be listed now may be there still.
    if let Ok(folders) = read(panels) {
        editor::write_first(panels, &folders);
        Panels::take(folders, cx);
    }
}

/// The panels folder, and how programs run there.
#[derive(Clone, Debug)]
pub(crate) struct Here {
    pub(crate) panels: PathBuf,
    /// Where programs are found, if not on this process's PATH.
    pub(crate) path: Option<String>,
}

impl Here {
    /// `program`, to run in the background.
    pub(super) fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = platform::background_command(program);
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        command
    }
}

/// The panel `name` in `panels`.
///
/// # Errors
///
/// Says that it isn't there, for people.
pub(super) fn find(panels: &Path, name: &str) -> Result<PanelFolder, String> {
    let listed = read(panels).unwrap_or_default();
    let panel = listed.into_iter().find(|panel| panel.name == name);
    panel.ok_or_else(|| "This panel is no longer there.".to_owned())
}

/// The panels in `folder`, by name. No folder is none.
pub(crate) fn read(folder: &Path) -> io::Result<Vec<PanelFolder>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries.collect::<io::Result<Vec<_>>>()?,
        Err(why) if why.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(why) => return Err(why),
    };
    let mut panels: Vec<PanelFolder> = entries
        .into_iter()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| {
            let written = std::fs::metadata(entry.path().join("view.tsx"))
                .and_then(|file| Ok((file.modified()?, file.len(), file.permissions())))
                .ok();
            PanelFolder {
                name: entry.file_name().to_string_lossy().into_owned(),
                config: config(&entry.path().join("panel.json")),
                view_written: format!("{written:?}"),
                origin: origin(&entry.path()),
            }
        })
        .filter(|panel| !panel.name.starts_with('.'))
        .collect();
    panels.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(panels)
}

/// The URL `folder` is a clone of, if it is one, from git's own file: git
/// itself would run for each panel at each look.
fn origin(folder: &Path) -> Option<String> {
    let config = std::fs::read_to_string(folder.join(".git/config")).ok()?;
    let (_, remote) = config.split_once("[remote \"origin\"]")?;
    let lines = remote.lines().map(str::trim);
    let mut lines = lines.take_while(|line| !line.starts_with('['));
    let url = lines.find_map(|line| line.strip_prefix("url")?.trim_start().strip_prefix('='))?;
    // git writes a backslash as two.
    Some(url.trim().replace(r"\\", r"\"))
}

/// The `panel.json` at `path`, whose command is this system's, or why it
/// can't be used.
pub(super) fn config(path: &Path) -> Result<PanelConfig, String> {
    let text = std::fs::read(path).map_err(|why| format!("panel.json can't be read: {why}."))?;
    let unreadable = |why| format!("panel.json doesn't read: {why}.");
    let mut fields: Map<String, Value> = serde_json::from_slice(&text).map_err(unreadable)?;
    fields.remove("$schema");
    // First, as a newer one may have fields that this Rho UI doesn't know.
    if let Some(made_for) = fields.remove("components") {
        let made_for = made_for
            .as_u64()
            .ok_or("\"components\" in panel.json isn't a whole number.")?;
        if made_for > COMPONENTS {
            return Err(format!(
                "This panel is made for version {made_for} of the components, and this Rho UI \
                 has version {COMPONENTS}. Update Rho UI."
            ));
        }
    }
    let mut config = PanelConfig::deserialize(Value::Object(fields)).map_err(unreadable)?;
    let mut field = "command";
    if let Some(windows) = config.windows.take().filter(|_| cfg!(windows)) {
        (config.command, field) = (windows, "windows");
    }
    if config.command.is_empty() {
        return Err(format!("panel.json names no program in \"{field}\"."));
    }
    Ok(config)
}
