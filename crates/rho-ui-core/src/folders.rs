//! A machine's folders, as its daemon's host calls read and make them:
//! what one holds ([`listing`]), the project it belongs to ([`real`]), the
//! ones made for sessions in no project ([`FolderMaker`]) and the clone
//! folder's ([`find_projects`]). A path follows its machine's rules
//! ([`PathStyle`]).

use std::path::{Path, PathBuf};

use crate::{FsListing, FsResolved, FsSubfolder, Host, HostError};

mod clones;
mod own;
mod path_style;
mod project;

pub use clones::{clone_root, find_projects, CloneRoot};
pub use own::{Folder, FolderMaker, Root};
pub use path_style::{tilde, PathStyle, Typed};
pub use project::{folder_name, url_name, without_owner, FolderProject};

/// What a folder holds, as [`listing`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    /// The folder with its symlinks resolved, if that could be read.
    /// Projects are kept resolved, so this tells a subfolder that is one
    /// already.
    pub real: Option<PathBuf>,
    /// Its subfolders, hidden ones too, sorted by name ignoring case.
    pub subfolders: Vec<FsSubfolder>,
}

/// Why a folder's subfolders couldn't be listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unlisted {
    /// Nothing is there.
    Gone,
    /// It is something else.
    NotFolder,
    /// The daemon may not read it.
    Denied,
    /// Another reason, in the daemon's words.
    Other(String),
}

impl std::fmt::Display for Unlisted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Gone => "it isn't there",
            Self::NotFolder => "it isn't a folder",
            Self::Denied => "permission denied",
            Self::Other(why) => why,
        })
    }
}

impl Listing {
    /// Its subfolders but hidden ones.
    pub fn visible(&self) -> impl Iterator<Item = &FsSubfolder> {
        let subfolders = self.subfolders.iter();
        subfolders.filter(|subfolder| !is_hidden(&subfolder.name))
    }

    /// What the daemon listed of a folder, its subfolders sorted.
    fn new(listing: FsListing) -> Result<Self, Unlisted> {
        match listing {
            FsListing::Listed {
                real, subfolders, ..
            } => Ok(Self {
                real: real.map(|real| PathBuf::from(real.as_str())),
                subfolders: sorted(subfolders),
            }),
            FsListing::Gone => Err(Unlisted::Gone),
            FsListing::NotFolder => Err(Unlisted::NotFolder),
            FsListing::Denied => Err(Unlisted::Denied),
            FsListing::Failed { message, .. } => Err(Unlisted::Other(message)),
            _ => Err(Unlisted::Other(
                "Rho answered in a way Rho UI doesn't know".to_owned(),
            )),
        }
    }
}

/// A folder that is there, as the daemon resolved it.
#[derive(Debug, PartialEq, Eq)]
pub struct Resolved {
    /// Its path, with symlinks resolved.
    pub real: PathBuf,
    /// Its project's folder, resolved: its repository's main checkout, or
    /// the folder itself.
    pub root: PathBuf,
}

impl Resolved {
    /// The folder the daemon resolved, if it is one.
    fn new(resolved: Option<FsResolved>) -> Option<Self> {
        match resolved? {
            FsResolved::Folder { real, project, .. } => Some(Self {
                real: PathBuf::from(real.as_str()),
                root: PathBuf::from(project.as_str()),
            }),
            _ => None,
        }
    }
}

/// Lists `folder`'s subfolders through `host` at once, or says why they
/// can't be.
///
/// # Errors
///
/// Says why if the machine can't be read.
pub async fn listing(host: &Host, folder: &Path) -> Result<Result<Listing, Unlisted>, HostError> {
    let looked = host.look(None, Some(folder)).await?;
    let listing = looked.listing.ok_or(HostError::Unknown)?;
    Ok(Listing::new(listing))
}

/// `folder` through `host`, resolved, with its project; `None` if it isn't
/// a folder.
///
/// # Errors
///
/// Says why if the machine can't be read.
pub async fn real(host: &Host, folder: &Path) -> Result<Option<Resolved>, HostError> {
    let looked = host.look(Some(folder), None).await?;
    Ok(Resolved::new(looked.resolved))
}

/// Whether a folder named `name` is hidden: its name starts with a dot.
pub fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

/// `subfolders`, sorted by name, ignoring case.
fn sorted(mut subfolders: Vec<FsSubfolder>) -> Vec<FsSubfolder> {
    subfolders
        .sort_by_cached_key(|subfolder| (subfolder.name.to_lowercase(), subfolder.name.clone()));
    subfolders
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HostPath;

    /// A listing is sorted whatever the names' case, and tells hidden
    /// folders and why a folder can't be listed.
    #[test]
    fn a_listing_is_sorted_and_tells_hidden_folders() {
        let folder = |name: &str| FsSubfolder::new(name, None);
        let listed = Listing::new(FsListing::Listed {
            real: Some(HostPath::new("/w")),
            subfolders: vec![folder("web"), folder(".git"), folder("Api")],
        })
        .expect("it lists");
        assert_eq!(listed.real.as_deref(), Some(Path::new("/w")));
        assert_eq!(
            listed.subfolders,
            [folder(".git"), folder("Api"), folder("web")]
        );
        let visible: Vec<&str> = listed.visible().map(|f| f.name.as_str()).collect();
        assert_eq!(visible, ["Api", "web"]);
        assert_eq!(Listing::new(FsListing::Denied), Err(Unlisted::Denied));
    }
}
