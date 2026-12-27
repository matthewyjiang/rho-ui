//! What an editor needs to complete and check a panel's `view.tsx` without
//! npm: the types of the `rho-ui` module, and a `tsconfig.json` that finds
//! them, which a panel's own extends. They are of the Rho UI that runs.

use std::{fs, io, path::Path};

use rho_ui_core::panel::PanelFolder;

/// Their folder in the panels folder. Its dot keeps it from being a panel.
const NAME: &str = ".rho-ui";

const FILES: [(&str, &str); 2] = [
    ("rho-ui.d.ts", include_str!("../../panel/rho-ui.d.ts")),
    ("tsconfig.json", include_str!("tsconfig.json")),
];

/// Writes the files that `panels` lacks or has from another version, once it
/// holds a panel: `listed` are those in it.
#[expect(
    clippy::print_stderr,
    reason = "rho-ui has no log; stderr reaches the terminal or the journal"
)]
pub(crate) fn write(panels: &Path, listed: &[PanelFolder]) {
    if listed.is_empty() {
        return;
    }
    let folder = panels.join(NAME);
    if let Err(error) = write_changed(&folder) {
        eprintln!("rho-ui: couldn't write {}: {error}", folder.display());
    }
}

/// [`write`] for who follows the folder, and hears of what it writes: only
/// where there are none. Two apps of different versions would otherwise each
/// put the other's right without end.
pub(super) fn write_first(panels: &Path, listed: &[PanelFolder]) {
    if !panels.join(NAME).exists() {
        write(panels, listed);
    }
}

/// Leaves a file that is right as it is, so that the start of Rho UI is no
/// change to whoever follows the folder.
fn write_changed(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    for (name, text) in FILES {
        let path = folder.join(name);
        if fs::read(&path).is_ok_and(|had| had == text.as_bytes()) {
            continue;
        }
        fs::write(path, text)?;
    }
    Ok(())
}
