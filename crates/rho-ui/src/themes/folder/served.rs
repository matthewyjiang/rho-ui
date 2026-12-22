//! What `rho-ui serve` does with the custom themes folder for its pages:
//! looks whether it changed, and adds the themes they send.

use std::path::Path;

use super::{json_files, read, write_new};
use crate::themes::{custom::Problem, too_long, Themes};

/// A theme file as a look at the folder finds it: its name, length and when
/// it changed.
pub(crate) type Stamp = (std::ffi::OsString, u64, Option<std::time::SystemTime>);

/// The `.json` files in `folder` as they are now, in order: they differ once
/// one is added, saved or removed.
pub(crate) fn stamps(folder: &Path) -> Vec<Stamp> {
    let mut stamps: Vec<Stamp> = json_files(folder)
        .filter_map(|path| {
            let file = std::fs::metadata(&path).ok();
            Some((
                path.file_name()?.to_owned(),
                file.as_ref().map_or(0, std::fs::Metadata::len),
                file.and_then(|file| file.modified().ok()),
            ))
        })
        .collect();
    stamps.sort();
    stamps
}

/// Adds a page's theme file, `text`, to `folder`, unless a file there has
/// that text: the page may not have heard that it was added.
///
/// # Errors
///
/// Says why, in words for people, if `text` is too long, doesn't read beside
/// the themes there, or can't be written.
pub(crate) fn add_checked(folder: &Path, text: &str) -> Result<(), String> {
    // As the end of the page's sentence.
    let said = |problem: Problem| problem.to_string().trim_end_matches('.').to_owned();
    if let Some(problem) = too_long(text) {
        return Err(said(problem));
    }
    let files = read(folder);
    let bare = text.strip_prefix('\u{feff}').unwrap_or(text);
    if files.iter().any(|file| file.text.as_deref() == Ok(bare)) {
        return Ok(());
    }
    let mut themes = Themes::bundled();
    themes.load_custom(files);
    let parsed = themes.check(Ok(text)).map_err(said)?;
    let first = parsed.themes.first().ok_or_else(|| said(Problem::Empty))?;
    std::fs::create_dir_all(folder)
        .and_then(|()| write_new(folder, &first.name, text))
        .map(drop)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use rho_ui_core::server::wire::MAX_THEME_BYTES;

    use super::add_checked;

    /// The server alone decides where a page's theme goes: a file of its own
    /// in the folder, whatever its name says, never over or through what is
    /// there. One that doesn't read, or is too long, leaves nothing.
    #[test]
    fn a_page_s_theme_becomes_a_new_file_or_nothing() {
        let dir = tempfile::tempdir().expect("a config folder");
        // Made by the first theme.
        let folder = dir.path().join("themes");
        let theme = |name: &str| format!(r#"{{"themes": [{{"name": "{name}"}}]}}"#);
        let names = || {
            let entries = std::fs::read_dir(&folder).expect("the folder");
            let name = |entry: std::io::Result<std::fs::DirEntry>| {
                entry.expect("an entry").file_name().into_string()
            };
            let mut names: Vec<String> =
                entries.map(name).map(|name| name.expect("UTF-8")).collect();
            names.sort();
            names
        };

        assert_eq!(add_checked(&folder, &theme("../../Up/x.json")), Ok(()));
        assert_eq!(
            add_checked(&folder, &theme("../../Up/x.json")),
            Ok(()),
            "again"
        );
        assert_eq!(names(), ["up-x-json.json"]);

        // One's file name is taken, the next one's by a link out of there.
        let outside = dir.path().join("settings");
        std::os::unix::fs::symlink(&outside, folder.join("ink.json")).expect("a link");
        assert_eq!(add_checked(&folder, &theme("Up x JSON")), Ok(()));
        assert_eq!(add_checked(&folder, &theme("Ink")), Ok(()));
        assert!(!outside.exists(), "nothing is written through the link");
        let all = [
            "ink-2.json",
            "ink.json",
            "up-x-json-2.json",
            "up-x-json.json",
        ];
        assert_eq!(names(), all);

        let long = format!("{}{}", theme("Long"), " ".repeat(MAX_THEME_BYTES));
        let taken = format!("{} ", theme("Ink"));
        for refused in ["{", &taken, &theme("rho Dark"), &long] {
            let added = add_checked(&folder, refused);
            assert!(added.is_err(), "{refused:.60}");
        }
        assert_eq!(names(), all, "and no part of a file is left");
    }
}
