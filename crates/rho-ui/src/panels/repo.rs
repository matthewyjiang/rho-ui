//! Adds panels from git repositories, updates them and removes panels, for
//! the app and for a page of `rho-ui serve`, with this machine's git.

use std::{
    io,
    path::Path,
    time::{Duration, SystemTime},
};

use async_io::Timer;
use rho_ui_core::panel::{PanelChange, PanelsChanged};

use super::{
    folder::{self, Here},
    program,
};
use crate::{cloning::Source, repo};

/// Makes `change`, and says what panels there are then.
///
/// # Errors
///
/// Says why it didn't, in git's words where git did. The panels are then as
/// they were.
pub(crate) async fn change(here: Here, change: PanelChange) -> Result<PanelsChanged, String> {
    let said = match change {
        PanelChange::Add { url } => add(&here, url.trim()).await.map(|()| None),
        PanelChange::Update { name } => update(&here, &name).await.map(Some),
        PanelChange::Remove { name } => remove(&here, &name).await,
    }?;
    let panels = folder::read(&here.panels).map_err(|why| unread(&why))?;
    Ok(PanelsChanged { panels, said })
}

fn unread(why: &io::Error) -> String {
    format!("The panels folder can't be read: {why}.")
}

/// How the name of a folder starts that a repository is cloned to. No panel is
/// listed by a name with a dot.
const ADDING: &str = ".adding-";

/// Clones the repository at `url` beside the panels, and makes it one of
/// them once it proved to be a panel.
async fn add(here: &Here, url: &str) -> Result<(), String> {
    let unusable = "Type a git repository's URL, such as https://github.com/owner/repo.";
    let source = Source::typed(url).ok_or(unusable)?;
    // On Windows the URL of a folder may have backslashes.
    let name = Path::new(source.folder()).file_name().ok_or(unusable)?;
    let panels = &here.panels;
    let unwritten = |why| format!("The panels folder can't be written to: {why}.");
    std::fs::create_dir_all(panels).map_err(unwritten)?;
    let is_new = || {
        let listed = folder::read(panels).map_err(|why| unread(&why))?;
        let is_it = |origin: &String| repository(origin) == repository(url);
        let known = listed
            .iter()
            .find(|panel| panel.origin.as_ref().is_some_and(is_it));
        known.map_or(Ok(()), |panel| {
            Err(format!("It's already there, as {}.", panel.name))
        })
    };
    is_new()?;
    // It is deleted when dropped.
    let folder = tempfile::Builder::new()
        .prefix(ADDING)
        .tempdir_in(panels)
        .map_err(unwritten)?;
    let clone = [
        "clone",
        "--quiet",
        "--origin=origin",
        "--",
        &source.url,
        ".",
    ];
    git(here, folder.path(), &clone)
        .await
        .map_err(|why| explained(why, &source.url, "add"))?;
    let config = folder.path().join("panel.json");
    if !config.exists() {
        return Err("This repository has no panel.json, so it isn't a panel.".to_owned());
    }
    folder::config(&config)?;
    let name = name.to_string_lossy();
    let name = name.trim_start_matches('.');
    let names = (2..).map(|n| format!("{name}-{n}"));
    for name in std::iter::once(name.to_owned()).chain(names) {
        let to = panels.join(name);
        if to.exists() {
            continue;
        }
        // Another clone of it, by this Rho UI or one beside it, may have come
        // first. One of the same name that comes from here on takes it, and
        // this can't be renamed to it then.
        is_new()?;
        match rename(folder.path(), &to).await {
            Err(_) if to.exists() => {}
            done => return done.map_err(unwritten),
        }
    }
    unreachable!("there are more numbers than folders")
}

/// Deletes the clones in `panels` that were cut short, as by quitting Rho UI.
/// One that isn't older `now` than git may take can still be under way.
pub(crate) fn clear_unfinished(panels: &Path, now: SystemTime) {
    let entries = std::fs::read_dir(panels).into_iter().flatten().flatten();
    for entry in entries {
        let written = entry.metadata().and_then(|folder| folder.modified());
        let age = written.ok().and_then(|at| now.duration_since(at).ok());
        if entry.file_name().to_string_lossy().starts_with(ADDING)
            && age.is_some_and(|age| age > PanelChange::DEADLINE)
        {
            // What can't be deleted now is tried again at the next start.
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// What tells the repository at `url` from others, whichever way it is
/// reached. A web address's case doesn't count, as on GitHub. A port of ssh's
/// own does, as another server may answer there.
pub(super) fn repository(url: &str) -> String {
    let at = url
        .strip_prefix("ssh://")
        .and_then(|at| at.split('/').next()?.rsplit('@').next());
    let port = at.and_then(|at| at.rsplit_once(':')).map(|(_, port)| port);
    // An IPv6 address has colons too.
    let port = port
        .filter(|port| *port != "22" && port.bytes().all(|byte| byte.is_ascii_digit()))
        .unwrap_or_default();
    match repo::web_url(url) {
        Some(page) => page
            .split_once("://")
            .map_or_default(|(_, at)| format!("{}:{port}", at.to_lowercase())),
        None => url
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .to_owned(),
    }
}

/// Has the panel `name` follow its repository, and says what it is at. git
/// touches nothing if a file changed here is in the way.
async fn update(here: &Here, name: &str) -> Result<String, String> {
    let origin = folder::find(&here.panels, name)?
        .origin
        .ok_or("This panel isn't a clone of a git repository.")?;
    let folder = here.panels.join(name);
    let head = || git(here, &folder, &["rev-parse", "--short", "HEAD"]);
    let before = head().await?;
    // The user's git may be set to rebase, which takes no local edit, or to
    // stash one that is in the way.
    let pull = [
        "pull",
        "--no-rebase",
        "--no-autostash",
        "--ff-only",
        "--quiet",
    ];
    git(here, &folder, &pull)
        .await
        .map_err(|why| explained(why, &origin, "update"))?;
    let now = head().await?;
    Ok(if before == now {
        format!("Up to date, at {now}")
    } else {
        format!("Updated from {before} to {now}")
    })
}

/// Deletes the panel `name`, and says so if files of it are left. It is no
/// panel any more once it is in a folder whose name has a dot.
async fn remove(here: &Here, name: &str) -> Result<Option<String>, String> {
    folder::find(&here.panels, name)?;
    let undeleted = |why| format!("Its folder can't be deleted: {why}.");
    let gone = tempfile::Builder::new()
        .prefix(".removed-")
        .tempdir_in(&here.panels)
        .map_err(undeleted)?;
    rename(&here.panels.join(name), &gone.path().join(name))
        .await
        .map_err(undeleted)?;
    let left = gone.path().display().to_string();
    let deleted = gone.close();
    Ok(deleted
        .err()
        .map(|why| format!("Some of its files are left in {left}: {why}.")))
}

/// How long a folder that is in use is waited for: a program that was just
/// ended still has it for a moment.
const IN_USE: Duration = Duration::from_secs(2);

/// Renames the folder `from` as `to`. On Windows, one that a program runs in
/// or has a file of open can't be yet.
async fn rename(from: &Path, to: &Path) -> io::Result<()> {
    const LOOK: Duration = Duration::from_millis(50);
    let mut left = IN_USE;
    loop {
        match std::fs::rename(from, to) {
            Err(_) if cfg!(windows) && !left.is_zero() => {
                left = left.saturating_sub(LOOK);
                Timer::after(LOOK).await;
            }
            done => return done,
        }
    }
}

/// `why` git couldn't reach the repository at `url`, in a sentence if the
/// user can do something about it: git and ssh say it in several lines, or
/// that they may not ask. `again` is what to try then.
pub(super) fn explained(why: String, url: &str, again: &str) -> String {
    let page = repo::web_url(url);
    let Some(host) = page.as_deref().and_then(|page| page.split('/').nth(2)) else {
        return why;
    };
    let said = |words| why.contains(words);
    if said("could not read Username for") || said("could not read Password for") {
        // GitHub asks for a login also where there is nothing.
        format!(
            "There is no repository at this address, or it is private \
             and Git on this computer isn't signed in to {host}."
        )
    } else if said("Repository not found.") || said("fatal: repository '") && said("' not found") {
        format!("It isn't on {host}, or this computer's git login can't see it.")
    } else if said("Permission denied (") {
        format!(
            "{host} didn't accept this computer's SSH key, or the key is locked. \
             Add it to your account there, or unlock it with ssh-add, then {again} it again."
        )
    } else if said("Host key verification failed.") && !said("IDENTIFICATION HAS CHANGED") {
        format!(
            "This computer doesn't know {host}'s SSH key yet. \
             Connect to it once with ssh in a terminal, then {again} it again."
        )
    } else if said("Could not resolve host") {
        format!("This computer can't find {host}. Check the address and the network.")
    } else {
        why
    }
}

/// What git prints for `args` in `folder`. Neither it nor ssh asks for
/// anything, in a terminal or a window.
///
/// # Errors
///
/// In git's own words, if it fails.
async fn git(here: &Here, folder: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = here.command("git");
    command
        .args(args)
        .current_dir(folder)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        // Both ask with a program, and this names none. ssh's `BatchMode`
        // would take the place of an ssh command the user has set.
        .env("GIT_ASKPASS", "")
        .env("SSH_ASKPASS", "")
        .env("SSH_ASKPASS_REQUIRE", "force")
        // `explained` reads English.
        .env("LC_ALL", "C");
    let limit = PanelChange::DEADLINE;
    let ended = program::ended(command, String::new(), limit)
        .await
        .map_err(|why| format!("git can't run: {why}."))?;
    let Some((code, stdout, stderr)) = ended else {
        let minutes = limit.as_secs() / 60;
        return Err(format!("git took longer than {minutes} minutes."));
    };
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    match code {
        Some(0) => Ok(text(&stdout)),
        _ if stderr.is_empty() => Err("git failed, and didn't say why.".to_owned()),
        _ => Err(text(&stderr)),
    }
}
