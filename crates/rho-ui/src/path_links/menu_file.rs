//! A file as a link's menu offers it.

use std::path::Path;

use rho_ui_core::text_links::FileUrl;

use super::{slashed_root, within, FileLink, Located, PathLinks};

impl PathLinks {
    /// `located`, a file a link opens, as its menu offers it: its whole
    /// path, and its path from the root that holds it, if one does.
    pub(crate) fn file_link(&self, located: &Located) -> FileLink {
        let absolute = self.absolute(&located.target().path);
        let relative = self
            .roots
            .iter()
            .find_map(|root| within(root, &absolute))
            .map(str::to_owned);
        FileLink {
            located: located.clone(),
            absolute,
            relative,
        }
    }

    /// The file at `path` in folder `root`, `/` between its names, as a
    /// link's menu offers it.
    pub(crate) fn file_in(&self, root: &Path, path: &str) -> FileLink {
        let absolute = format!("{}/{path}", slashed_root(root));
        self.file_link(&self.located(&absolute, None, None))
    }

    /// The file `link` goes to, at its line, from the session's folder unless
    /// its path is absolute.
    pub(crate) fn file_at(&self, link: &FileUrl) -> FileLink {
        self.file_link(&self.located(&self.absolute(&link.path), link.line, link.column))
    }
}
