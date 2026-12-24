//! The machine's triggers (`rho/triggers/*`): each sends its prompt to a
//! session on a schedule, when its check prints something new, or when run
//! by hand. Agents and `rho triggers` add them; a client lists, runs,
//! pauses and deletes them.

use rho_protocol::{
    methods, DaemonFeature, ListedTrigger, TriggerRunAnswer, TriggersListParams,
    TriggersPauseParams, TriggersRemoveParams, TriggersRunParams,
};

use super::{Daemon, DaemonError, DaemonInfo};

impl DaemonInfo {
    /// Whether it keeps triggers (`triggers`, rho 3.33 on).
    pub fn keeps_triggers(&self) -> bool {
        self.features.contains(&DaemonFeature::Triggers)
    }
}

impl Daemon {
    /// Every trigger on the machine, by name. From then on each change
    /// arrives as [`super::DaemonEvent::TriggersChanged`], which may
    /// overtake this answer on its way to the caller: it is the newer one.
    ///
    /// # Errors
    ///
    /// Fails if the daemon rejects the request, as one whose
    /// [`DaemonInfo::keeps_triggers`] is false, or the connection is gone.
    pub async fn triggers(&self) -> Result<Vec<ListedTrigger>, DaemonError> {
        let list = self
            .client
            .request::<methods::TriggersList>(&TriggersListParams::default())
            .await?;
        Ok(list.triggers)
    }

    /// Runs the trigger `name` now, its check first, if it has one. Answers
    /// once a session has the run, or the check found nothing new, which
    /// takes as long as the check does.
    ///
    /// # Errors
    ///
    /// Fails if there is no such trigger, its check fails, no session can
    /// take the run, it ran as often as it may, or the connection is gone.
    pub async fn run_trigger(&self, name: &str) -> Result<TriggerRunAnswer, DaemonError> {
        let params = TriggersRunParams::new(name, None);
        let answer = self.client.request::<methods::TriggersRun>(&params).await?;
        Ok(answer)
    }

    /// Pauses the trigger `name`: it runs only by hand until
    /// [`Self::resume_trigger`].
    ///
    /// # Errors
    ///
    /// Fails if there is no such trigger, or the connection is gone.
    pub async fn pause_trigger(&self, name: &str) -> Result<(), DaemonError> {
        self.set_trigger_paused(TriggersPauseParams::new(name, true))
            .await
    }

    /// Has the paused trigger `name` run by itself again.
    ///
    /// # Errors
    ///
    /// As [`Self::pause_trigger`].
    pub async fn resume_trigger(&self, name: &str) -> Result<(), DaemonError> {
        self.set_trigger_paused(TriggersPauseParams::new(name, false))
            .await
    }

    async fn set_trigger_paused(&self, params: TriggersPauseParams) -> Result<(), DaemonError> {
        self.client
            .request::<methods::TriggersPause>(&params)
            .await?;
        Ok(())
    }

    /// Deletes the trigger `name`. A turn it started goes on.
    ///
    /// # Errors
    ///
    /// As [`Self::pause_trigger`].
    pub async fn delete_trigger(&self, name: &str) -> Result<(), DaemonError> {
        self.client
            .request::<methods::TriggersRemove>(&TriggersRemoveParams::new(name))
            .await?;
        Ok(())
    }
}
