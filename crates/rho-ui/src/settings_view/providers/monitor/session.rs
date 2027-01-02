//! What the steps ask of the daemon, and the confirmations it answers with.

use std::cell::Cell;

use gpui_kit::ForegroundExecutor;
use rho_ui_core::{
    MonitorFailure, MonitorGetResponse, MonitorPreview, MonitorState, MonitorValidateResponse,
    ProxySetupError as Error,
};

use super::{App, Association, Availability, Coverage, Daemon, Diagnosis, Inspection, Intent};
#[cfg(test)]
use super::{Dispatch, Mount, Rc};

enum Confirmation {
    Test(MonitorPreview),
    Enable(String),
}

pub(super) struct Session {
    pub(super) daemon: Daemon,
    confirmation: Cell<Option<Confirmation>>,
    executor: ForegroundExecutor,
    #[cfg(test)]
    fixture: Option<Dispatch>,
}

impl Session {
    pub(super) fn new(daemon: Daemon, cx: &App) -> Self {
        Self {
            daemon,
            confirmation: Cell::default(),
            executor: cx.foreground_executor().clone(),
            #[cfg(test)]
            fixture: cx.try_global::<Mount>().map(|mount| Rc::clone(&mount.0)),
        }
    }

    pub(super) fn discard(&self) {
        #[cfg(test)]
        if let Some(send) = &self.fixture {
            return send(Intent::Discard);
        }
        self.confirmation.set(None);
        let daemon = self.daemon.clone();
        self.executor
            .spawn(async move {
                let _ = daemon.monitor_preview(None).await;
            })
            .detach();
    }

    pub(super) async fn run(&self, intent: Intent) {
        #[cfg(test)]
        if let Some(send) = &self.fixture {
            return send(intent);
        }
        let receipt = self.confirmation.take();
        match intent {
            Intent::Inspect(tx) => {
                let _ = tx.send(self.inspect().await);
            }
            Intent::Destination(url, tx) => {
                let _ = tx.send(self.destination(url).await);
            }
            Intent::Test(key, tx) => {
                if let Some(Confirmation::Test(preview)) = receipt {
                    let _ = tx.send(self.test(preview, key).await);
                }
            }
            Intent::Enable(tx) => {
                if let Some(Confirmation::Enable(validation)) = receipt {
                    let result = self
                        .daemon
                        .enable_monitor(validation)
                        .await
                        .map_err(|error| match error {
                            Error::Store => "Check the credential store.",
                            Error::Conflict => {
                                "The confirmation expired. Test the destination again."
                            }
                            _ => "Check the connection and current monitoring.",
                        });
                    let _ = tx.send(result);
                }
            }
            #[cfg(test)]
            Intent::Discard => unreachable!(),
        }
    }

    async fn inspect(&self) -> Availability {
        match self.daemon.monitor_preview(None).await {
            Ok(reply) => {
                inspection(&reply).map_or(Availability::Inapplicable, Availability::Available)
            }
            Err(Error::Unsupported) => Availability::UpdateRequired,
            Err(Error::Denied) => Availability::Inapplicable,
            Err(_) => Availability::Unavailable,
        }
    }

    async fn destination(&self, url: String) -> Result<(Inspection, String), Diagnosis> {
        let reply = self
            .daemon
            .monitor_preview(Some(url))
            .await
            .map_err(|e| match e {
                Error::Invalid => Diagnosis::Address,
                _ => Diagnosis::Lost,
            })?;
        let current = inspection(&reply).ok_or(Diagnosis::Inventory)?;
        let preview = reply.preview.ok_or(Diagnosis::Inventory)?;
        let destination = preview.destination.clone();
        self.confirmation.set(Some(Confirmation::Test(preview)));
        Ok((current, destination))
    }

    async fn test(&self, preview: MonitorPreview, key: String) -> Result<Coverage, Diagnosis> {
        match self
            .daemon
            .test_monitor(preview, key)
            .await
            .map_err(|_| Diagnosis::Lost)?
        {
            MonitorValidateResponse::Ready {
                validation,
                eligible,
                skipped,
            } => {
                self.confirmation
                    .set(Some(Confirmation::Enable(validation)));
                Ok(Coverage { eligible, skipped })
            }
            MonitorValidateResponse::Failed { reason } => Err(match reason {
                MonitorFailure::Certificate => Diagnosis::Trust,
                MonitorFailure::Connection => Diagnosis::Network,
                MonitorFailure::Denied => Diagnosis::Refused,
                MonitorFailure::Unsupported => Diagnosis::Plugin,
                MonitorFailure::Redirect => Diagnosis::Redirect,
                MonitorFailure::RateLimited => Diagnosis::Throttled,
                MonitorFailure::TimedOut { seconds } => Diagnosis::Timeout(seconds),
                MonitorFailure::TooLarge {
                    budget,
                    limit,
                    observed,
                } => Diagnosis::Budget {
                    name: budget,
                    limit,
                    observed,
                },
                _ => Diagnosis::Inventory,
            }),
            _ => Err(Diagnosis::Inventory),
        }
    }
}

fn inspection(reply: &MonitorGetResponse) -> Option<Inspection> {
    let state = match reply.state {
        MonitorState::Off => Association::Off,
        MonitorState::CurrentProfile => Association::ThisProfile,
        MonitorState::Other => Association::Other,
        _ => return None,
    };
    Some((reply.inference_base.clone()?, state))
}
