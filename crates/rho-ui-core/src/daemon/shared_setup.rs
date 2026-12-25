//! The calls behind settings kept the same on several machines
//! (`rho/shared/*`): reading one machine's, starting, publishing, following,
//! overriding and stopping there. `shared_setup.rs` puts several machines
//! together.

use std::{
    future::Future,
    pin::pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use futures::{
    future::{select, BoxFuture, Either},
    FutureExt as _, TryFutureExt as _,
};
use rho_protocol::{
    methods::{
        self, SharedFollowParams, SharedGetParams, SharedItem, SharedMoved as Moved,
        SharedOnlyHereParams, SharedSetParams, SharedSetup, SharedStartParams, SharedStatus,
        SharedStopParams, SharedWriter,
    },
    ClientError, ConfigSchemaParams, DaemonFeature, ErrorCode, SettingKey,
};

use super::{Daemon, DaemonError, DaemonInfo};
use crate::shared_setup::{pending, Pending, Reading};

/// Why a machine didn't take a shared value or one of its own. Nothing was
/// written then.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// It isn't as the person saw it, and which part: show the new state,
    /// and ask again.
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
    /// It stopped, and left the settings that `kept` names as they are: they
    /// changed since, or would leave Auto to a classifier nobody there agreed
    /// to. Empty unless it was asked to put them back.
    Now {
        /// Each setting's key, or its group's leading one.
        kept: Vec<SettingKey>,
    },
    /// It had stopped already, as another machine passed that on, which
    /// puts nothing back.
    Before,
    /// It refused, and didn't answer whether it had stopped before.
    Unknown,
}

impl DaemonInfo {
    /// Whether it can keep settings the same as other machines'
    /// (`shared_setup`), whether or not it does.
    pub fn shares_settings(&self) -> bool {
        self.features.contains(&DaemonFeature::SharedSetup)
    }
}

/// How long an answer is waited for, and whether one took longer.
#[derive(Clone)]
pub(super) struct AnswerLimit {
    /// Makes the wait after which an answer counts as none.
    wait: Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>,
    missed: Arc<AtomicBool>,
}

impl Daemon {
    /// This connection, but with each answer about shared settings given up
    /// as [`DaemonError::NoAnswer`] once the future ends that `limit` makes
    /// for it: the client waits for ever, also for a Rho that hangs. After
    /// one that was given up nothing more is asked, but to stop sharing. The
    /// caller brings the timer, as it has the clock.
    #[must_use]
    pub fn answering_within<F>(&self, limit: impl Fn() -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = ()> + Send + 'static,
    {
        Self {
            answer_limit: Some(AnswerLimit {
                wait: Arc::new(move || limit().boxed()),
                missed: Arc::default(),
            }),
            ..self.clone()
        }
    }

    /// Whether an answer to this clone, or to a clone of it, was given up.
    pub fn missed_answer(&self) -> bool {
        let limit = self.answer_limit.as_ref();
        limit.is_some_and(|limit| limit.missed.load(Ordering::Relaxed))
    }

    /// Asks for `answer`, unless one was given up before.
    async fn in_time<T, E: From<DaemonError>>(
        &self,
        answer: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        if self.missed_answer() {
            return Err(DaemonError::NoAnswer.into());
        }
        self.wait_for(answer).await
    }

    /// Waits for `answer`, as long as this clone does.
    async fn wait_for<T, E: From<DaemonError>>(
        &self,
        answer: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let Some(limit) = &self.answer_limit else {
            return answer.await;
        };
        match select(pin!(answer), (limit.wait)()).await {
            Either::Left((answer, _)) => answer,
            Either::Right(_) => {
                limit.missed.store(true, Ordering::Relaxed);
                Err(DaemonError::NoAnswer.into())
            }
        }
    }

    /// Reads this machine's settings as other machines may share them,
    /// whether or not it shares any yet. Changes nothing.
    ///
    /// # Errors
    ///
    /// If the connection is gone. A `config.toml` that is being saved or
    /// doesn't load is an answer: [`Reading::trouble`].
    pub async fn shared_setup(&self) -> Result<Reading, DaemonError> {
        let schema = ConfigSchemaParams {};
        let read = async {
            futures::try_join!(
                self.shared_get(),
                async {
                    let schema = self
                        .client
                        .request::<methods::ConfigSchemaAnswered>(&schema);
                    Ok(schema.await?)
                },
                self.mesh(),
            )
        };
        let (setup, schema, mesh) = self.in_time(read).await?;
        let identity = self.info.identity().map(|identity| identity.id.clone());
        Ok(Reading::new(setup, schema, identity, mesh.links))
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
        let params = SharedStartParams::default();
        let start = self.client.request::<methods::SharedStart>(&params);
        let started = self.in_time(start.map_err(DaemonError::from)).await?;
        started
            .writer
            .ok_or_else(|| DaemonError::Refused("Rho didn't start syncing settings".to_owned()))
    }

    /// Makes a change for all machines, or passes one on that another machine
    /// made. Neither lets this machine use a value a person must allow.
    ///
    /// # Errors
    ///
    /// [`Refusal::Moved`] if what is shared, or this machine's own value
    /// where the change publishes it, isn't as it was read, and
    /// [`Refusal::Unusable`] for a value wrong on every machine.
    pub(crate) async fn share(&self, params: &SharedSetParams) -> Result<SharedItem, Refusal> {
        let shared = self.client.request::<methods::SharedSet>(params);
        self.in_time(shared.map_err(refusal)).await
    }

    /// Has this machine use the shared value, as
    /// [`crate::shared_setup::Held::follow`] asks. The one call that lets a
    /// value in that allows agents more, or replaces an override.
    ///
    /// # Errors
    ///
    /// [`Refusal::Moved`] if anything the person saw has changed.
    pub async fn follow_shared(&self, params: &SharedFollowParams) -> Result<SharedItem, Refusal> {
        let followed = self.client.request::<methods::SharedFollow>(params);
        self.in_time(followed.map_err(refusal)).await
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
        let pinned = self.client.request::<methods::SharedOnlyHere>(params);
        self.in_time(pinned.map_err(refusal)).await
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
        let stop = self.client.request::<methods::SharedStop>(params);
        match self.wait_for(stop.map_err(DaemonError::from)).await {
            Ok(stopped) => Ok(Stopped::Now {
                kept: stopped.skipped,
            }),
            Err(DaemonError::Conflict(why)) => match self.in_time(self.shared_get()).await {
                Ok(setup) if setup.writer.is_none() => Ok(Stopped::Before),
                Ok(_) => Err(DaemonError::Conflict(why)),
                Err(error) if error.lost_answer() => Ok(Stopped::Unknown),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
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
                return Refusal::Moved(moved.unwrap_or(Moved::Unknown));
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
