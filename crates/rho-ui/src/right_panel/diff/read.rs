//! Reads the uncommitted changes in a session's folder from git, through its
//! machine's daemon: those of the repository it is in, or else those of each
//! repository in it.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    pin::pin,
    sync::Arc,
};

use futures::stream::{self, StreamExt as _};
use gpui_kit::{BackgroundExecutor, SharedString};
use rho_ui_core::{Host, Patch};

use super::group::Group;
use crate::{
    folders::NoHost,
    path_links::{slashed_root, within},
};

/// The most of the patches the surface parses and shows, in bytes; past it,
/// the whole files that fit, and the summary says where it stopped.
/// In a debug build, an 8 MiB patch of 363 new Rust files parsed in 79 ms
/// off the UI thread, and giving it to Kit's diff view took 26 ms on it,
/// with 7 ms frames after; 2 MiB took 27 ms and 5 ms.
pub(in crate::right_panel) const PATCH_LIMIT: u64 = 8 << 20;

/// How many repositories are read at once. Of 160 with 8 changed files each,
/// rho on the same machine diffed all in 1.0 s, 4, 8 or 16 at once, and in
/// 2.6 s one by one; over a link with a 65 ms round trip 4 took 5.7 s, 8
/// 2.9 s and 16 1.5 s. The daemon streams at most 64 to a connection.
const AT_ONCE: usize = 16;

/// One repository's changes, as last read.
#[derive(Clone)]
pub(super) struct Repository {
    /// The last patch read.
    patch: Arc<Patch>,
    /// The files parsed from it, and what to say of them, under its folder
    /// from the session's; under no name if the session's is in it.
    pub(super) group: Group,
    /// Whether it couldn't be read, for the reason the group's note has.
    failed: bool,
}

impl Repository {
    /// What fits in `room` bytes of `patch`, read from the repository, parsed
    /// on `executor`.
    async fn parse(
        name: Option<SharedString>,
        mut patch: Patch,
        room: u64,
        executor: &BackgroundExecutor,
    ) -> Result<Self, String> {
        let parsing = executor.spawn(async move {
            cut(&mut patch, room);
            let group = Group::parse(name, patch.top.clone(), &patch.bytes)?;
            Ok::<_, String>((patch, group))
        });
        let (patch, mut group) = parsing.await?;
        if group.name.is_some() && patch.truncated && group.files.is_empty() {
            let limit = PATCH_LIMIT >> 20;
            let note = format!("Too large to show here: the diff stops at {limit} MiB.");
            group.note = Some(note.into());
        }
        Ok(Self {
            patch: Arc::new(patch),
            group,
            failed: false,
        })
    }

    /// The repository at `top`, which couldn't be read for `why`.
    fn failed(name: SharedString, top: PathBuf, why: String) -> Self {
        Self {
            patch: Arc::default(),
            group: Group {
                name: Some(name),
                top,
                files: Vec::new(),
                note: Some(why.into()),
            },
            failed: true,
        }
    }
}

/// What a read of the changes found.
#[derive(Clone, Default)]
pub(super) struct Found {
    /// The repositories read, by name; none if the session's folder is
    /// neither in one nor holds any.
    pub(super) repositories: Vec<Repository>,
    /// Those not read, as the ones before them have [`PATCH_LIMIT`] of
    /// changes.
    pub(super) unread: Vec<SharedString>,
    /// Whether the folder may hold more, as the search for them ran out of
    /// time.
    pub(super) cut_short: bool,
}

impl Found {
    /// The repositories to list: those with changes, and those with something
    /// to say.
    fn listed(&self) -> impl Iterator<Item = &Repository> {
        self.repositories.iter().filter(|repository| {
            !repository.group.files.is_empty() || repository.group.note.is_some()
        })
    }

    /// The files to list.
    pub(super) fn groups(&self) -> Vec<Group> {
        let listed = self.listed();
        listed.map(|repository| repository.group.clone()).collect()
    }

    /// Whether there are more changes than [`PATCH_LIMIT`].
    pub(super) fn truncated(&self) -> bool {
        let mut repositories = self.repositories.iter();
        repositories.any(|repository| repository.patch.truncated)
    }

    /// Whether `other` lists the same changes, and says as much of them.
    pub(super) fn lists_as(&self, other: &Self) -> bool {
        let said = |it: &'_ Repository| {
            let Group { name, note, .. } = &it.group;
            (name.clone(), Arc::clone(&it.patch), note.clone())
        };
        self.listed().map(said).eq(other.listed().map(said))
    }

    /// These, with the changes `last` had of each repository that can't be
    /// read any more.
    pub(super) fn keeping(mut self, last: &Self) -> Self {
        for repository in self.repositories.iter_mut().filter(|it| it.failed) {
            let mut before = last.repositories.iter();
            if let Some(last) = before.find(|it| it.group.name == repository.group.name) {
                repository.patch = Arc::clone(&last.patch);
                repository.group.files.clone_from(&last.group.files);
            }
        }
        self
    }
}

/// Reads the changes in `folder` through `host`, and parses them on
/// `executor`. If it holds several repositories, `landed` has what was found
/// so far as each is read, once there is something to list and one could be
/// read; later ones only add to it.
///
/// # Errors
///
/// Fails, in words for people, if none can be read.
pub(super) async fn read(
    host: Result<Host, NoHost>,
    folder: PathBuf,
    executor: BackgroundExecutor,
    mut landed: impl FnMut(&Found),
) -> Result<Found, String> {
    let host = host.map_err(|why| why.to_string())?;
    let patch = host.diff(&folder, PATCH_LIMIT).await;
    if let Some(patch) = patch.map_err(|why| why.to_string())? {
        let repository = Repository::parse(None, patch, PATCH_LIMIT, &executor).await?;
        return Ok(Found {
            repositories: vec![repository],
            ..Found::default()
        });
    }
    let looked = host.repos(&[folder], Vec::new()).await;
    let looked = looked.map_err(|why| why.to_string())?;
    let Some(looked) = looked.into_iter().next() else {
        return Ok(Found::default());
    };
    let project = slashed_root(Path::new(looked.project.as_str()));
    let mut folders: Vec<(SharedString, PathBuf)> = looked
        .repos
        .iter()
        .map(|repository| {
            let top = PathBuf::from(repository.folder.as_str());
            let folder = slashed_root(&top);
            let name = within(&project, &folder).unwrap_or(&folder).to_owned();
            (name.into(), top)
        })
        .collect();
    // The daemon has the last used first, which would move them about.
    folders.sort();

    let mut found = Found {
        cut_short: looked.repos_cut_short,
        ..Found::default()
    };
    let room = Cell::new(PATCH_LIMIT);
    let (host, room) = (&host, &room);
    let mut patches = pin!(stream::iter(folders.iter().enumerate())
        .map(|(ix, (name, top))| async move { (ix, name, top, host.diff(top, room.get()).await) })
        .buffered(AT_ONCE));
    while let Some((ix, name, top, patch)) = patches.next().await {
        let repository = match patch {
            // Named by the search a moment ago: a bare one, whose files are
            // elsewhere, or one git won't open, as another user's. Rho
            // answers the same for both.
            Ok(None) => Err("Git finds no working files here.".to_owned()),
            Ok(Some(patch)) => {
                Repository::parse(Some(name.clone()), patch, room.get(), &executor).await
            }
            Err(why) => Err(why.to_string()),
        };
        let repository =
            repository.unwrap_or_else(|why| Repository::failed(name.clone(), top.clone(), why));
        let read = u64::try_from(repository.patch.bytes.len()).unwrap_or(u64::MAX);
        room.set(room.get().saturating_sub(read));
        let full = repository.patch.truncated;
        found.repositories.push(repository);
        if full {
            let unread = folders[ix + 1..].iter();
            found.unread = unread.map(|(name, _)| name.clone()).collect();
            break;
        }
        let readable = found.repositories.iter().any(|it| !it.failed);
        if readable && found.listed().next().is_some() {
            landed(&found);
        }
    }
    // As when the connection is gone.
    match found.repositories.as_slice() {
        [first, ..] if found.repositories.iter().all(|it| it.failed) => {
            Err(first.group.note.clone().unwrap_or_default().into())
        }
        _ => Ok(found),
    }
}

/// Leaves in `patch` the whole files that fit in `room` bytes, less than it
/// was read with if the ones before it took some since.
fn cut(patch: &mut Patch, room: u64) {
    const START: &[u8] = b"\ndiff --git ";
    let room = usize::try_from(room).unwrap_or(usize::MAX);
    if patch.bytes.len() <= room {
        return;
    }
    let searched = &patch.bytes[..patch.bytes.len().min(room + START.len() - 1)];
    let last = searched.windows(START.len()).rposition(|at| at == START);
    patch.bytes.truncate(last.map_or(0, |at| at + 1));
    patch.truncated = true;
}
