//! A machine's clone folder, where repositories are cloned: the folders in
//! it are projects without being added ([`find_projects`]).

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use super::{PathStyle, Unlisted};
use crate::{Host, HostError};

/// The projects in the clone folder `folder`, the setting, on the machine
/// `host` works on, whose paths follow `style`: each folder in it but
/// hidden ones, through a symlink too, sorted, from the folder resolved.
/// None when the folder isn't there yet, as before the first clone; `None`
/// if the machine or the folder can't be read.
pub async fn find_projects(host: &Host, folder: &str, style: PathStyle) -> Option<Vec<PathBuf>> {
    let folder = clone_root(host, folder, style).await.ok()?.path;
    match super::listing(host, &folder).await.ok()? {
        Ok(listing) => {
            let real = listing.real.as_deref().unwrap_or(&folder);
            let mut found: Vec<PathBuf> = listing
                .visible()
                .map(|subfolder| style.join(real, OsStr::new(&subfolder.name)))
                .collect();
            found.sort();
            Some(found)
        }
        Err(Unlisted::Gone | Unlisted::NotFolder) => Some(Vec::new()),
        Err(Unlisted::Denied | Unlisted::Other(_)) => None,
    }
}

/// Where a machine's clone folder is, as [`clone_root`] finds it.
#[derive(Clone, Debug)]
pub struct CloneRoot {
    /// The clone folder.
    pub path: PathBuf,
    /// The machine's home folder.
    pub home: PathBuf,
}

/// The folder the clone folder setting `folder` names on the machine `host`
/// works on, whose paths follow `style`, from the homes its daemon names.
///
/// # Errors
///
/// Fails if the daemon can't say where its homes are.
pub async fn clone_root(
    host: &Host,
    folder: &str,
    style: PathStyle,
) -> Result<CloneRoot, HostError> {
    let info = host.info().await?;
    let (home, rho_home) = (
        Path::new(info.home.as_str()),
        Path::new(info.rho_home.as_str()),
    );
    Ok(CloneRoot {
        path: clone_folder(folder, home, rho_home, style),
        home: home.to_path_buf(),
    })
}

/// The folder the clone folder setting `folder` names on a machine whose
/// paths follow `style`, with `home` as its home and `rho_home` as its rho
/// home: `projects` in the rho home when empty, from `home` when relative,
/// and `~` as `home`.
fn clone_folder(folder: &str, home: &Path, rho_home: &Path, style: PathStyle) -> PathBuf {
    if folder.is_empty() {
        return style.join(rho_home, OsStr::new("projects"));
    }
    style
        .resolve(home, Some(home), folder)
        .unwrap_or_else(|| home.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clone folder setting names `projects` in the rho home when
    /// empty, and a folder from home otherwise, `~` included.
    #[test]
    fn the_clone_folder_setting_names_a_folder_from_home() {
        let (home, rho_home) = (Path::new("/home/me"), Path::new("/data/rho"));
        let folder = |setting| clone_folder(setting, home, rho_home, PathStyle::Posix);
        assert_eq!(folder(""), Path::new("/data/rho/projects"));
        assert_eq!(folder("~"), home);
        assert_eq!(folder("~/code"), Path::new("/home/me/code"));
        assert_eq!(folder("code"), Path::new("/home/me/code"));
        assert_eq!(folder("/srv/code/"), Path::new("/srv/code"));
    }
}
