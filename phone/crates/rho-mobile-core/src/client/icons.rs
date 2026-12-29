//! One connection's repository observations. A badge subscribes even before
//! the folder is known: naming a repository may leave the row unchanged.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

use futures::{
    future::{BoxFuture, Shared},
    FutureExt,
};
use rho_ui_core::{
    project_icon::{self, ProjectIcon, Scheme, Spotted},
    Daemon, GitFolder, Host, HostError,
};
use tokio::sync::watch;

use super::{Client, ClientError};
use crate::lock;

type Pixels = (u32, u32, Arc<[u8]>);

type Load = Shared<BoxFuture<'static, Result<Option<[Pixels; 2]>, ()>>>;

struct Icon {
    spotted: Spotted,
    pixels: OnceLock<Load>,
}

#[derive(Clone, Default)]
struct Badge {
    confirmed: Option<[Pixels; 2]>,
    observed: Option<Arc<Icon>>,
}

impl Badge {
    fn result(&self) -> Option<Result<Option<[Pixels; 2]>, ()>> {
        self.observed.as_ref()?.pixels.get()?.clone().now_or_never()
    }

    fn pixels(&self) -> Option<[Pixels; 2]> {
        match self.result() {
            Some(Ok(pixels)) => pixels,
            _ => self.confirmed.clone(),
        }
    }

    fn for_scheme(&self, scheme: Scheme) -> Option<Pixels> {
        self.pixels().map(|[light, dark]| match scheme {
            Scheme::Light => light,
            Scheme::Dark => dark,
        })
    }
}

#[derive(Default)]
pub(crate) struct Icons(Mutex<HashMap<String, watch::Sender<Badge>>>);

impl Icons {
    pub(super) fn clear(&self) {
        lock(&self.0).clear();
    }

    /// Move subscribers and confirmed art, but not pending reads. Late
    /// repository replies can only write to the old connection's empty map.
    pub(super) fn reconnect(&self) -> Self {
        let entries = std::mem::take(&mut *lock(&self.0));
        for entry in entries.values() {
            entry.send_modify(|badge| {
                badge.confirmed = badge.pixels();
                badge.observed = None;
            });
        }
        Self(Mutex::new(entries))
    }

    pub(crate) async fn repos(
        &self,
        host: &Host,
        folders: &[PathBuf],
    ) -> Result<Vec<GitFolder>, HostError> {
        let candidates = project_icon::CANDIDATES
            .iter()
            .map(|file| (*file).to_owned())
            .collect();
        let read = host.repos(folders, candidates).await?;
        let mut icons = lock(&self.0);
        for folder in &read {
            let spotted = folder.icon.as_ref().and_then(Spotted::from_git);
            let entry = icons.entry(folder.project.as_str().to_owned()).or_default();
            entry.send_if_modified(|current| {
                match (&current.observed, &spotted) {
                    (None, None) if current.confirmed.is_none() => return false,
                    (Some(old), Some(new))
                        if new.unchanged_since(&old.spotted)
                            && !matches!(current.result(), Some(Err(()))) =>
                    {
                        return false
                    }
                    _ => {}
                }
                current.confirmed = spotted.as_ref().and_then(|_| current.pixels());
                current.observed = spotted.map(|spotted| {
                    Arc::new(Icon {
                        spotted,
                        pixels: OnceLock::new(),
                    })
                });
                true
            });
        }
        Ok(read)
    }
}

impl Client {
    pub(crate) fn project_host(&self, machine: &str) -> Result<(Daemon, Arc<Icons>), ClientError> {
        let link = self.inner.machine(machine)?;
        let state = link.state();
        let daemon = state
            .daemon
            .clone()
            .ok_or_else(|| ClientError::NotConnected {
                machine: machine.to_owned(),
            })?;
        Ok((daemon, Arc::clone(&state.icons)))
    }

    /// Subscribes to this root on the current pairing, even when offline.
    pub fn project_badge(&self, machine: &str, root: &str, scheme: Scheme) -> Option<ProjectBadge> {
        let link = self.inner.machine(machine).ok()?;
        let state = link.state();
        if state.gone {
            return None;
        }
        let changes = lock(&state.icons.0)
            .entry(root.to_owned())
            .or_default()
            .subscribe();
        drop(state);
        Some(ProjectBadge {
            inner: Arc::clone(&self.inner),
            link,
            changes,
            scheme,
            root: PathBuf::from(root),
        })
    }
}

/// One mounted badge following a project on a single pairing.
pub struct ProjectBadge {
    inner: Arc<super::Inner>,
    link: Arc<super::MachineLink>,
    changes: watch::Receiver<Badge>,
    scheme: Scheme,
    root: PathBuf,
}

impl std::fmt::Debug for ProjectBadge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectBadge")
            .field("scheme", &self.scheme)
            .finish_non_exhaustive()
    }
}

impl ProjectBadge {
    /// Straight RGBA for the first paint, without waiting for the network.
    pub fn current(&self) -> Option<Pixels> {
        if self.changes.has_changed().is_err() {
            return None;
        }
        self.changes.borrow().for_scheme(self.scheme)
    }

    /// Shows the latest pixels or initials (`None`) until the pairing ends.
    pub async fn watch(self, mut show: impl FnMut(Option<Pixels>)) {
        let Self {
            inner,
            link,
            mut changes,
            scheme,
            root,
        } = self;
        loop {
            let badge = changes.borrow_and_update().clone();
            if let Some(icon) = &badge.observed {
                let daemon = link.state().daemon.clone();
                if let Some(host) = daemon.as_ref().and_then(Daemon::host) {
                    let load = icon.pixels.get_or_init(|| {
                        let task = inner.handle.spawn(load_icon(
                            Arc::clone(&link),
                            host.clone(),
                            root.clone(),
                            icon.spotted.clone(),
                        ));
                        async move { task.await.unwrap_or(Err(())) }
                            .boxed()
                            .shared()
                    });
                    tokio::select! {
                        _ = load.clone() => {}
                        changed = changes.changed() => {
                            if changed.is_err() { break; }
                            continue;
                        }
                    }
                }
            }
            if matches!(changes.has_changed(), Ok(false)) && lock(&inner.machines).serves(&link) {
                show(badge.for_scheme(scheme));
            }
            if changes.changed().await.is_err() {
                break;
            }
        }
        show(None);
    }
}

async fn load_icon(
    link: Arc<super::MachineLink>,
    host: Host,
    root: PathBuf,
    spotted: Spotted,
) -> Result<Option<[Pixels; 2]>, ()> {
    if ProjectIcon::settle(None, &spotted).is_some() {
        return Ok(None);
    }
    let _permit = link.icon_reads.lock().await;
    let Some(icon) = project_icon::read(&host, &root, spotted)
        .await
        .map_err(|_| ())?
    else {
        return Err(());
    };
    let ProjectIcon::Read(file) = icon else {
        return Ok(None);
    };
    tokio::task::spawn_blocking(move || {
        let draw = |scheme| {
            // The 16-point inset at 3x display scale.
            let image = file.decode(48, scheme).ok()?;
            Some((
                image.width(),
                image.height(),
                Arc::<[u8]>::from(image.into_raw()),
            ))
        };
        let light = draw(Scheme::Light)?;
        let dark = if file.themed {
            draw(Scheme::Dark)?
        } else {
            light.clone()
        };
        Some([light, dark])
    })
    .await
    .map_err(|_| ())
}
