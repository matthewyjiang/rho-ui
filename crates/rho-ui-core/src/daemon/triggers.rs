//! The machine's triggers (`rho/triggers/*`): each sends its prompt to a
//! session on a schedule, when its check prints something new, or when run
//! by hand. A client adds, changes, lists, runs, pauses and deletes them.

use rho_protocol::{
    methods, DaemonFeature, ListedTrigger, Trigger, TriggerRunAnswer, TriggersListParams,
    TriggersPauseParams, TriggersRemoveParams, TriggersRunParams, TriggersSaveParams,
};

use super::{Daemon, DaemonError, DaemonInfo};

impl DaemonInfo {
    /// Whether it keeps triggers (`triggers`, rho 3.33 on).
    pub fn keeps_triggers(&self) -> bool {
        self.features.contains(&DaemonFeature::Triggers)
    }

    /// Whether it says how each saved turn ended (`past_turn_end`), which it
    /// has done as long as it has kept triggers.
    pub fn tells_past_ends(&self) -> bool {
        self.keeps_triggers()
    }

    /// Whether a trigger may run once ([`rho_protocol::TriggerTime::Once`],
    /// rho 3.36 on).
    pub fn takes_one_time_triggers(&self) -> bool {
        self.features.contains(&DaemonFeature::TriggerOnce)
    }

    /// Whether a trigger may have a daily limit of its own; an earlier
    /// daemon ignores it.
    pub fn takes_trigger_limit(&self) -> bool {
        self.features.contains(&DaemonFeature::TriggerDailyLimit)
    }

    /// Whether a trigger may name the agent and the permission mode of its
    /// new sessions; an earlier daemon ignores both.
    pub fn takes_trigger_agent_and_mode(&self) -> bool {
        self.features.contains(&DaemonFeature::TriggerAgentAndMode)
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

    /// Adds `trigger` for a person, or replaces the one of its name. Answers
    /// once a new check has run, which takes as long as the check does.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses it, as when its check fails, or the
    /// connection is gone.
    pub async fn save_trigger(&self, trigger: Trigger) -> Result<(), DaemonError> {
        self.client
            .request::<methods::TriggersSave>(&TriggersSaveParams::new(trigger))
            .await?;
        Ok(())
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
