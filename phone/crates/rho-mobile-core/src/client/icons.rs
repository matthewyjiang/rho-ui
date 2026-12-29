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

type Badge = watch::Sender<Option<Arc<Icon>>>;
type Pixels = (u32, u32, Arc<[u8]>);

type Load = Shared<BoxFuture<'static, Result<Option<[Pixels; 2]>, ()>>>;

struct Icon {
    spotted: Spotted,
    pixels: OnceLock<Load>,
}

#[derive(Default)]
pub(crate) struct Icons(Mutex<HashMap<String, Badge>>);

impl Icons {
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
                match (current.as_ref(), spotted.as_ref()) {
                    (None, None) => return false,
                    (Some(old), Some(new))
                        if new.unchanged_since(&old.spotted)
                            && !matches!(
                                old.pixels.get().cloned().and_then(FutureExt::now_or_never),
                                Some(Err(()))
                            ) =>
                    {
                        return false
                    }
                    _ => {}
                }
                *current = spotted.map(|spotted| {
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

    /// Shows a project's badge as straight RGBA, or initials (`None`), until
    /// its connection ends or the view drops this future.
    pub async fn watch_project_icon(
        &self,
        machine: &str,
        root: &str,
        scheme: Scheme,
        mut show: impl FnMut(Option<Pixels>),
    ) {
        let Ok(link) = self.inner.machine(machine) else {
            return;
        };
        let (daemon, mut changes) = {
            let state = link.state();
            let Some(daemon) = state.daemon.clone() else {
                return;
            };
            let receiver = lock(&state.icons.0)
                .entry(root.to_owned())
                .or_default()
                .subscribe();
            (daemon, receiver)
        };
        let Some(host) = daemon.host() else { return };
        loop {
            let icon = changes.borrow_and_update().clone();
            if let Some(icon) = icon {
                let load = icon.pixels.get_or_init(|| {
                    let task = self.inner.handle.spawn(load_icon(
                        Arc::clone(&link),
                        host.clone(),
                        PathBuf::from(root),
                        icon.spotted.clone(),
                    ));
                    async move { task.await.unwrap_or(Err(())) }
                        .boxed()
                        .shared()
                });
                let pixels = load.clone().await.ok().flatten();
                if matches!(changes.has_changed(), Ok(false))
                    && lock(&self.inner.machines).serves(&link)
                {
                    show(pixels.map(|[light, dark]| match scheme {
                        Scheme::Light => light,
                        Scheme::Dark => dark,
                    }));
                }
            } else {
                show(None);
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
