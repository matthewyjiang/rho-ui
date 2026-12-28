//! The panels folder on this machine: `panels` beside the settings file,
//! with a folder for each panel that holds its `panel.json` and `view.tsx`.

use std::{
    io,
    path::{Path, PathBuf},
};

use gpui_kit::App;
use rho_ui_core::{
    panel::{PanelConfig, PanelFolder},
    platform::{self, AppDir},
};

use serde::Deserialize as _;
use serde_json::{Map, Value};

use super::Panels;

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
    // What can't be listed now may be there still.
    if let Some(Ok(folders)) = path().map(|folder| read(&folder)) {
        Panels::take(folders, cx);
    }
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
                .and_then(|file| Ok((file.modified()?, file.len())))
                .ok();
            PanelFolder {
                name: entry.file_name().to_string_lossy().into_owned(),
                config: config(&entry.path().join("panel.json")),
                view_written: format!("{written:?}"),
            }
        })
        .filter(|panel| !panel.name.starts_with('.'))
        .collect();
    panels.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(panels)
}

/// The `panel.json` at `path`, or why it can't be used.
fn config(path: &Path) -> Result<PanelConfig, String> {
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
    let config = PanelConfig::deserialize(Value::Object(fields)).map_err(unreadable)?;
    if config.command.is_empty() {
        return Err("panel.json names no program in \"command\".".to_owned());
    }
    Ok(config)
}
