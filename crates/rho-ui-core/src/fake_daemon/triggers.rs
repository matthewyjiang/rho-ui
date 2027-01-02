//! The fake daemon's triggers, `rho/triggers/*`: none by default, with no
//! clock. A test puts each there as the list shows it
//! ([`FakeDaemon::put_trigger`]), and puts it again to change it, which
//! every client that listed them hears of.

use std::sync::Arc;

use rho_protocol::{
    ErrorCode, JobState, ListedTrigger, RpcError, SessionId, TriggerHold, TriggerList, TriggerRun,
    TriggerRunAnswer, TriggerService, TriggerTarget, TriggerWatch, TriggersListParams,
    TriggersPauseParams, TriggersPauseResponse, TriggersRemoveParams, TriggersRemoveResponse,
    TriggersRunParams, TriggersSaveParams, TriggersSaveResponse,
};
use tokio::sync::watch;

use super::{hold, service::Fake, Answers, FakeDaemon};

/// Whether the fake daemon keeps triggers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TriggerMethods {
    /// It names `triggers`, and serves them.
    #[default]
    Served,
    /// It names them, but can't read them.
    Refused,
    /// As a daemon from before them.
    Missing,
}

/// The machine's triggers.
#[derive(Debug)]
pub(super) struct FakeTriggers {
    methods: TriggerMethods,
    list: watch::Sender<Arc<TriggerList>>,
}

impl FakeTriggers {
    pub(super) fn new(methods: TriggerMethods) -> Self {
        Self {
            methods,
            list: watch::Sender::default(),
        }
    }

    pub(super) fn served(&self) -> bool {
        self.methods != TriggerMethods::Missing
    }

    /// Publishes the list as `change` leaves it.
    fn change<T>(&self, change: impl FnOnce(&mut Vec<ListedTrigger>) -> T) -> T {
        let mut triggers = self.list.borrow().triggers.clone();
        let answer = change(&mut triggers);
        triggers.sort_by(|a, b| a.trigger.name.cmp(&b.trigger.name));
        self.list.send_replace(Arc::new(TriggerList::new(triggers)));
        answer
    }

    /// Changes the trigger `name`, or refuses, as rho does, if there is none.
    fn change_one<T>(
        &self,
        name: &str,
        change: impl FnOnce(&mut ListedTrigger) -> T,
    ) -> Result<T, RpcError> {
        self.change(|triggers| {
            triggers
                .iter_mut()
                .find(|listed| listed.trigger.name == name)
                .map(change)
        })
        .ok_or_else(|| no_trigger(name))
    }
}

fn no_trigger(name: &str) -> RpcError {
    RpcError::new(
        ErrorCode::InvalidParams,
        format!("there is no trigger {name}"),
    )
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's methods return futures; a change of the state has nothing to await"
)]
impl TriggerService for Fake {
    async fn list(&self, _: TriggersListParams) -> Result<TriggerWatch, RpcError> {
        let state = self.lock();
        if !state.triggers.served() {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this daemon keeps no triggers",
            ));
        }
        if state.triggers.methods == TriggerMethods::Refused {
            let message = "The triggers' file can't be read.";
            return Err(RpcError::new(ErrorCode::InternalError, message));
        }
        Ok(TriggerWatch::new(state.triggers.list.subscribe()))
    }

    /// Refuses, as rho does, a trigger with no prompt or whose check, which
    /// stands for what comes of it as in a run, fails.
    async fn save(&self, params: TriggersSaveParams) -> Result<TriggersSaveResponse, RpcError> {
        self.entry_write().await?;
        let trigger = params.trigger;
        let refused = |why: &str| Err(RpcError::new(ErrorCode::InvalidParams, why));
        if trigger.prompt.trim().is_empty() {
            return refused("a trigger needs a prompt");
        }
        if trigger.check.as_deref() == Some("false") {
            return refused("the check failed: exit status: 1");
        }
        self.lock().triggers.change(|triggers| {
            let old = triggers
                .iter()
                .position(|listed| listed.trigger.name == trigger.name)
                .map(|at| triggers.remove(at));
            let last_run = old.and_then(|old| old.last_run);
            triggers.push(ListedTrigger::new(trigger, None, last_run, None));
        });
        Ok(TriggersSaveResponse::default())
    }

    async fn pause(&self, params: TriggersPauseParams) -> Result<TriggersPauseResponse, RpcError> {
        self.lock().triggers.change_one(&params.name, |listed| {
            listed.trigger.paused = params.paused;
        })?;
        Ok(TriggersPauseResponse::default())
    }

    async fn remove(
        &self,
        params: TriggersRemoveParams,
    ) -> Result<TriggersRemoveResponse, RpcError> {
        let removed = self.lock().triggers.change(|triggers| {
            let before = triggers.len();
            triggers.retain(|listed| listed.trigger.name != params.name);
            triggers.len() < before
        });
        if removed {
            Ok(TriggersRemoveResponse::default())
        } else {
            Err(no_trigger(&params.name))
        }
    }

    /// Starts a run in the trigger's session. A check's command stands for
    /// what comes of it: `true` prints nothing new, `false` fails.
    async fn run(&self, params: TriggersRunParams) -> Result<TriggerRunAnswer, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::TriggerRuns).arrive();
        hold::released(wait).await?;
        self.lock().triggers.change_one(&params.name, |listed| {
            match listed.trigger.check.as_deref() {
                Some("true") => return Ok(TriggerRunAnswer::NothingNew),
                Some("false") => {
                    let message = "exit status: 1".to_owned();
                    listed.held = Some(TriggerHold::CheckFailed {
                        message: message.clone(),
                    });
                    return Err(RpcError::new(ErrorCode::InvalidParams, message));
                }
                _ => {}
            }
            let session = match &listed.trigger.target {
                TriggerTarget::Session { session } => session.clone(),
                _ => SessionId::new("started-by-trigger"),
            };
            let at = std::time::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_secs();
            listed.held = None;
            listed.last_run = Some(TriggerRun::new(
                at,
                None,
                session.clone(),
                JobState::Running,
            ));
            Ok(TriggerRunAnswer::Started { session })
        })?
    }
}

impl FakeDaemon {
    /// Can read its triggers from now on, if it couldn't.
    pub fn serve_triggers(&self) {
        self.service.lock().triggers.methods = TriggerMethods::Served;
    }

    /// Puts `listed` among the machine's triggers, in place of one of its
    /// name.
    pub fn put_trigger(&self, listed: ListedTrigger) {
        self.service.lock().triggers.change(|triggers| {
            triggers.retain(|other| other.trigger.name != listed.trigger.name);
            triggers.push(listed);
        });
    }

    /// Takes trigger `name` off the machine, as another client does.
    pub fn remove_trigger(&self, name: &str) {
        self.service
            .lock()
            .triggers
            .change(|triggers| triggers.retain(|listed| listed.trigger.name != name));
    }

    /// The machine's triggers, by name.
    pub fn triggers(&self) -> Vec<ListedTrigger> {
        self.service.lock().triggers.list.borrow().triggers.clone()
    }
}
