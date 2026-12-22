//! Single-use confirmations for one conversation on one connection.
use std::cell::Cell;

use gpui_kit::ForegroundExecutor;
use rho_ui_core::{
    CliProxyApiEndpoint as Endpoint, CliProxyApiKeyState as Key, CliProxyApiPreview as Preview,
    CliProxyApiWire as Wire, MonitorFailure, MonitorGetResponse, MonitorPreview, MonitorState,
    MonitorValidateResponse, ProxySetupError as Error,
};

use super::*;

const CHANGED: &str = "Provider changed. Review its current address and API before trying again.";
pub(super) const UPDATE: &str = "Update Rho on this machine to set up CLIProxyAPI.";
const UNCONFIRMED: &str = "Change not confirmed. Check the current provider before trying again.";

fn guidance(error: Error) -> &'static str {
    match error {
        Error::Unsupported => UPDATE,
        Error::Denied => "This connection can’t configure CLIProxyAPI.",
        Error::Invalid => "Check the API base URL and try again.",
        Error::Conflict => CHANGED,
        Error::Store => "Check the credential store and current provider before trying again.",
        Error::Environment => "Remove the environment override before replacing this key.",
        Error::Refused => "The provider refused the API key. Check the key and address.",
        Error::Unconfirmed => UNCONFIRMED,
    }
}

impl Address {
    fn read(endpoint: &Endpoint) -> Result<Self, &'static str> {
        let api = match endpoint.api {
            Wire::Responses => Api::Responses,
            Wire::ChatCompletions => Api::Chat,
            _ => return Err(UPDATE),
        };
        Ok(Self {
            base: endpoint.base_url.clone(),
            api,
        })
    }
    fn endpoint(self) -> Endpoint {
        Endpoint::new(
            self.base,
            match self.api {
                Api::Responses => Wire::Responses,
                Api::Chat => Wire::ChatCompletions,
            },
        )
    }
}

fn key_prompt(preview: &Preview) -> KeyPrompt {
    let blank = match preview.key_state {
        Key::Stored => Blank::Keep,
        Key::Keyless => Blank::NoKey,
        Key::Environment => return KeyPrompt::Environment,
        _ => return KeyPrompt::Unavailable,
    };
    match preview.store.selected_by {
        StoreSelectedBy::Default => KeyPrompt::ChooseStore(blank),
        StoreSelectedBy::Environment | StoreSelectedBy::Config => match blank {
            Blank::Keep => KeyPrompt::Keep,
            Blank::NoKey => KeyPrompt::Optional,
        },
        _ => KeyPrompt::Unavailable,
    }
}

pub(super) async fn read(daemon: &Daemon) -> Result<Option<Profile>, Problem> {
    let Some(preview) = daemon
        .cliproxyapi_preview(None)
        .await
        .map_err(|e| match e {
            Error::Unsupported => Problem::OlderRho,
            Error::Unconfirmed => {
                Problem::Said("Couldn’t read setup. Reopen Providers to try again.")
            }
            e => Problem::Said(guidance(e)),
        })?
    else {
        return Ok(None);
    };
    let Some(current) = preview.current else {
        return Ok(Some(Profile::New(
            Address::read(&preview.destination).map_err(Problem::Said)?,
        )));
    };
    let auth = if preview.key_state == Key::Stored {
        method(daemon, AuthKind::ApiKey).await
    } else {
        None
    };
    let address = Address::read(&current).map_err(Problem::Said)?;
    Ok(Some(Profile::Installed(address, auth)))
}

async fn method(daemon: &Daemon, kind: AuthKind) -> Option<String> {
    let providers = daemon.providers().await.ok()?;
    let mut methods = providers
        .into_iter()
        .flat_map(|p| p.methods)
        .filter(|m| m.provider == "cliproxyapi" && m.kind == kind);
    let auth = methods.next()?.auth;
    methods.next().is_none().then_some(auth)
}

enum Confirmation {
    Save(Preview),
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
            fixture: None,
        }
    }

    #[cfg(test)]
    pub(super) fn fixture(daemon: Daemon, send: Dispatch, cx: &App) -> Self {
        Self {
            fixture: Some(send),
            ..Self::new(daemon, cx)
        }
    }

    pub(super) fn discard(&self) {
        #[cfg(test)]
        if let Some(send) = &self.fixture {
            return send(Intent::Discard);
        }
        self.clear();
        let daemon = self.daemon.clone();
        self.executor
            .spawn(async move {
                let _ = daemon.monitor_preview(None).await;
            })
            .detach();
    }

    pub(super) async fn reload(&self) -> Option<Profile> {
        #[cfg(test)]
        if let Some(send) = &self.fixture {
            let (tx, rx) = channel();
            send(Intent::Reload(tx));
            return rx.await.ok().flatten();
        }
        read(&self.daemon).await.ok().flatten()
    }

    pub(super) fn clear(&self) {
        self.confirmation.set(None);
    }

    pub(super) async fn run(&self, profile: Profile, intent: Intent) {
        #[cfg(test)]
        if let Some(send) = &self.fixture {
            return send(intent);
        }
        let receipt = self.confirmation.take();
        match intent {
            Intent::Preview(candidate, tx) => {
                let _ = tx.send(self.preview(profile, candidate).await);
            }
            Intent::Save(key, tx) => {
                if let Some(Confirmation::Save(preview)) = receipt {
                    let _ = tx.send(self.save(preview, key).await);
                }
            }
            Intent::Reload(tx) => {
                let _ = tx.send(self.reload().await);
            }
            Intent::Discover(tx) => {
                let _ = tx.send(self.discover(&profile).await);
            }
            Intent::SignOut(auth, tx) => {
                let _ = tx.send(self.sign_out(&profile, &auth).await);
            }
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

    async fn preview(
        &self,
        profile: Profile,
        candidate: Address,
    ) -> Result<(Address, KeyPrompt), &'static str> {
        let preview = self
            .daemon
            .cliproxyapi_preview(Some(candidate.endpoint()))
            .await
            .map_err(guidance)?
            .ok_or(CHANGED)?;
        let expected = match profile {
            Profile::New(_) => None,
            Profile::Installed(current, _) => Some(current.endpoint()),
        };
        if preview.current != expected {
            return Err(CHANGED);
        }
        let result = (Address::read(&preview.destination)?, key_prompt(&preview));
        self.confirmation.set(Some(Confirmation::Save(preview)));
        Ok(result)
    }

    async fn save(&self, preview: Preview, key: Option<String>) -> Result<Discovery, &'static str> {
        let address = Address::read(&preview.destination)?;
        let answer = self
            .daemon
            .save_cliproxyapi(preview, key)
            .await
            .map_err(guidance)?;
        let profile = read(&self.daemon)
            .await
            .ok()
            .flatten()
            .filter(|p| matches!(p,Profile::Installed(a,_) if a==&address))
            .ok_or(
                "Provider saved, but the current profile couldn’t be confirmed. Reopen Providers.",
            )?;
        Ok(Discovery {
            profile,
            models: Daemon::cliproxyapi_count(&answer.refreshed),
            unchecked: answer.unchecked.is_some(),
        })
    }

    async fn sign_out(&self, profile: &Profile, auth: &str) -> Result<Profile, &'static str> {
        let Some(current) = read(&self.daemon).await.map_err(Problem::words)? else {
            return Err(CHANGED);
        };
        if &current != profile || !matches!(&current,Profile::Installed(_,Some(id)) if id==auth) {
            return Err(CHANGED);
        }
        self.daemon.logout(auth).await.map_err(|_| UNCONFIRMED)?;
        read(&self.daemon)
            .await
            .map_err(Problem::words)?
            .ok_or(CHANGED)
    }

    async fn discover(&self, profile: &Profile) -> Result<Option<u32>, &'static str> {
        let preview = self
            .daemon
            .cliproxyapi_preview(None)
            .await
            .map_err(guidance)?
            .ok_or(CHANGED)?;
        if &Address::read(preview.current.as_ref().ok_or(CHANGED)?)? != profile.address() {
            return Err(CHANGED);
        }
        let kind = match preview.key_state {
            Key::Keyless => AuthKind::Keyless,
            Key::Stored | Key::Environment => AuthKind::ApiKey,
            Key::StoreUnavailable => return Err(guidance(Error::Store)),
            _ => return Err(UPDATE),
        };
        let auth = method(&self.daemon, kind).await.ok_or(CHANGED)?;
        Ok(self.daemon.discover_cliproxyapi(auth).await.ok().flatten())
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
