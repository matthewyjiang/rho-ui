//! The calls behind settings kept the same on several machines
//! (`rho/shared/*`): reading one machine's, starting, publishing, following,
//! overriding and stopping there. `shared_setup.rs` puts several machines
//! together.

use rho_protocol::{
    methods::{
        self, SharedFollowParams, SharedGetParams, SharedItem, SharedMoved, SharedOnlyHereParams,
        SharedSetParams, SharedSetup, SharedStartParams, SharedStatus, SharedStopParams,
        SharedWriter,
    },
    ClientError, ConfigSchemaParams, DaemonFeature, ErrorCode, SettingKey,
};

use super::{Daemon, DaemonError, DaemonInfo};
use crate::shared_setup::{pending, Pending, Reading};

/// What changed since the person saw it, so that their answer isn't one to
/// what holds now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    /// The value for all machines.
    Shared,
    /// The machine's own value.
    Local,
    /// What the shared value would let agents do there.
    Allows,
    /// Something this client doesn't know.
    Unknown,
}

impl From<SharedMoved> for Moved {
    fn from(moved: SharedMoved) -> Self {
        match moved {
            SharedMoved::Shared => Self::Shared,
            SharedMoved::Local => Self::Local,
            SharedMoved::Allows => Self::Allows,
            _ => Self::Unknown,
        }
    }
}

/// Why a machine didn't take a shared value or one of its own. Nothing was
/// written then.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// It isn't as the person saw it: show the new state, and ask again.
    #[error("The settings changed. Check them again.")]
    Moved(Moved),
    /// The value can't be used there, and why.
    #[error("The value can't be used there")]
    Unusable(Pending),
    /// The call failed.
    #[error(transparent)]
    Failed(#[from] DaemonError),
}

/// What came of [`Daemon::stop_sharing`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// It stopped, and couldn't put back the settings that `kept` names, as
    /// they changed since; empty unless it was asked to.
    Now {
        /// Each setting's key, or its group's leading one.
        kept: Vec<SettingKey>,
    },
    /// It had stopped already, as another machine passed that on, which
    /// puts nothing back.
    Before,
}

impl DaemonInfo {
    /// Whether it can keep settings the same as other machines'
    /// (`shared_setup`), whether or not it does.
    pub fn shares_settings(&self) -> bool {
        self.features.contains(&DaemonFeature::SharedSetup)
    }
}

impl Daemon {
    /// Reads this machine's settings as other machines may share them,
    /// whether or not it shares any yet. Changes nothing.
    ///
    /// # Errors
    ///
    /// If the connection is gone. A `config.toml` that is being saved or
    /// doesn't load is an answer: [`Reading::trouble`].
    pub async fn shared_setup(&self) -> Result<Reading, DaemonError> {
        let schema = ConfigSchemaParams {};
        let (setup, schema, mesh) = futures::try_join!(
            self.shared_get(),
            async {
                let schema = self
                    .client
                    .request::<methods::ConfigSchemaAnswered>(&schema);
                Ok(schema.await?)
            },
            self.mesh(),
        )?;
        let identity = self.info.identity().map(|identity| identity.id.clone());
        Ok(Reading::new(
            setup,
            schema.schema.settings,
            identity,
            mesh.links,
        ))
    }

    async fn shared_get(&self) -> Result<SharedSetup, DaemonError> {
        let params = SharedGetParams::default();
        Ok(self.client.request::<methods::SharedGet>(&params).await?)
    }

    /// Has this machine share settings from now on, which changes none and
    /// shares none by itself. Returns the name it does so under, the one it
    /// has if it shares already.
    ///
    /// # Errors
    ///
    /// If its `config.toml` can't be read, or the connection is gone.
    pub async fn start_sharing(&self) -> Result<SharedWriter, DaemonError> {
        let started = self
            .client
            .request::<methods::SharedStart>(&SharedStartParams::default())
            .await?;
        started
            .writer
            .ok_or_else(|| DaemonError::Refused("Rho didn't start syncing settings".to_owned()))
    }

    /// Makes a change for all machines, or passes one on that another machine
    /// made. Neither lets this machine use a value a person must allow.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] if what is shared, or this machine's own
    /// value where the change publishes it, isn't as it was read, and
    /// [`DaemonError::Refused`] for a value wrong on every machine.
    pub(crate) async fn share(&self, params: &SharedSetParams) -> Result<SharedItem, DaemonError> {
        Ok(self.client.request::<methods::SharedSet>(params).await?)
    }

    /// Has this machine use the shared value, as
    /// [`crate::shared_setup::Held::follow`] asks. The one call that lets a
    /// value in that allows agents more, or replaces an override.
    ///
    /// # Errors
    ///
    /// [`Refusal::Moved`] if anything the person saw has changed.
    pub async fn follow_shared(&self, params: &SharedFollowParams) -> Result<SharedItem, Refusal> {
        let followed = self.client.request::<methods::SharedFollow>(params).await;
        followed.map_err(refusal)
    }

    /// Gives this machine a value of its own, as
    /// [`crate::shared_setup::Held::only_here`] asks: the setting as it is
    /// then.
    ///
    /// # Errors
    ///
    /// [`Refusal::Moved`] if the setting changed since it was read, here or
    /// for all machines, and [`Refusal::Unusable`] for a value this machine
    /// can't use.
    pub async fn override_setting(
        &self,
        params: &SharedOnlyHereParams,
    ) -> Result<SharedItem, Refusal> {
        let pinned = self.client.request::<methods::SharedOnlyHere>(params).await;
        pinned.map_err(refusal)
    }

    /// Stops sharing settings here, as
    /// [`crate::shared_setup::Overview::stops`] asks.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Conflict`] while `config.toml` is being saved, or when
    /// the machine started sharing anew since it was read: it still shares.
    /// Also fails if its settings can't be put back, or the connection is
    /// gone.
    pub async fn stop_sharing(&self, params: &SharedStopParams) -> Result<Stopped, DaemonError> {
        match self.client.request::<methods::SharedStop>(params).await {
            Ok(stopped) => Ok(Stopped::Now {
                kept: stopped.skipped,
            }),
            Err(error) => match DaemonError::from(error) {
                DaemonError::Conflict(why) => match self.shared_get().await?.writer {
                    None => Ok(Stopped::Before),
                    Some(_) => Err(DaemonError::Conflict(why)),
                },
                error => Err(error),
            },
        }
    }
}

/// What a refused change says beside its message.
fn refusal(error: ClientError) -> Refusal {
    if let ClientError::Rpc { error, .. } = &error {
        let data = error.data.clone();
        match error.error_code() {
            Some(ErrorCode::ConfigConflict) => {
                let moved = data.and_then(|data| serde_json::from_value(data).ok());
                return Refusal::Moved(moved.map_or(Moved::Unknown, |m: SharedMoved| m.into()));
            }
            Some(ErrorCode::InvalidParams) => {
                let status = data.and_then(|data| serde_json::from_value(data).ok());
                if let Some(why) = status
                    .as_ref()
                    .and_then(|status: &SharedStatus| pending(status))
                {
                    return Refusal::Unusable(why);
                }
            }
            _ => {}
        }
    }
    Refusal::Failed(error.into())
}
