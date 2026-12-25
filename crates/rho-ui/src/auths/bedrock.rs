//! Signing a machine in to AWS Bedrock. Its region and profile go to rho's
//! config before the sign-in, as rho signs in with what that holds, so a
//! sign-in that sets them has them put back unless it succeeds: as it
//! fails, is cancelled, as Rho UI quits, or once a connection lost with it
//! is back.

use std::future::Future;

use futures::future::join_all;
use gpui_kit::{AsyncApp, Context, WeakEntity};
use rho_ui_core::{
    is_aws_login, AuthStatus, AuthSummary, BedrockEntry, BedrockSetup, Daemon, DaemonError,
    ModelListRefresh, ModelRefreshOutcome, ProviderChange, BEDROCK,
};

use super::{Auths, Login, MachineAuths, Note, Profiles, ANOTHER_UNDER_WAY};
use crate::machines::MachineId;

/// Sets Bedrock's region and profile on one machine for a sign-in.
pub(super) struct Setting {
    auths: WeakEntity<Auths>,
    machine: MachineId,
    daemon: Daemon,
    setup: BedrockSetup,
    /// Whether another sign-in to Bedrock is under way, whose region and
    /// profile this would replace.
    refused: bool,
    cx: AsyncApp,
}

impl Setting {
    /// Runs `sign_in` with them set. Unless it fails, what they replaced is
    /// kept until the sign-in's end is known.
    pub(super) async fn before<T>(
        &mut self,
        sign_in: impl AsyncFnOnce() -> Result<T, DaemonError>,
    ) -> Result<T, DaemonError> {
        if self.refused {
            return Err(DaemonError::Busy(ANOTHER_UNDER_WAY.to_owned()));
        }
        let done = match self.set().await {
            Ok(()) => sign_in().await,
            Err(error) => Err(error),
        };
        if done.is_err() {
            // Tried again as the machine connects, or signs in, next.
            let _ = put_back(&self.auths, &self.daemon, &self.machine, &mut self.cx).await;
        }
        done
    }

    /// Runs `sign_in`, whose answer is its end, with them set.
    pub(super) async fn around<T>(
        &mut self,
        sign_in: impl AsyncFnOnce() -> Result<T, DaemonError>,
    ) -> Result<T, DaemonError> {
        let done = self.before(sign_in).await;
        if done.is_ok() {
            settled(&self.auths, &self.machine, &mut self.cx);
        }
        done
    }

    async fn set(&mut self) -> Result<(), DaemonError> {
        // What an earlier sign-in couldn't put back.
        put_back(&self.auths, &self.daemon, &self.machine, &mut self.cx).await?;
        let Some(change) = self.daemon.plan_bedrock(&self.setup).await? else {
            return Ok(());
        };
        // Kept before it is sent: its answer may be lost.
        let _ = self.auths.update(&mut self.cx, |auths, _| {
            auths.unsettled.insert(self.machine.clone(), change.clone());
        });
        self.daemon.make_provider_change(&change).await
    }
}

/// Puts back what a sign-in to Bedrock left in `machine`'s config.
pub(super) async fn put_back(
    auths: &WeakEntity<Auths>,
    daemon: &Daemon,
    machine: &MachineId,
    cx: &mut AsyncApp,
) -> Result<(), DaemonError> {
    let unsettled = auths.read_with(cx, |auths, _| auths.unsettled.get(machine).cloned());
    if let Ok(Some(change)) = unsettled {
        daemon.undo_provider_change(&change).await?;
        settled(auths, machine, cx);
    }
    Ok(())
}

/// Nothing of a sign-in to Bedrock is left to put back on `machine`.
fn settled(auths: &WeakEntity<Auths>, machine: &MachineId, cx: &mut AsyncApp) {
    let _ = auths.update(cx, |auths, _| auths.unsettled.remove(machine));
}

/// Bedrock's region and profile, if `profiles`, just read from `daemon`,
/// say its rho has Bedrock.
pub(super) async fn read(
    daemon: &Daemon,
    profiles: &Result<Vec<AuthSummary>, DaemonError>,
) -> Option<BedrockEntry> {
    let listed = profiles.as_ref().ok()?;
    if !listed.iter().any(|profile| profile.provider == BEDROCK) {
        return None;
    }
    daemon.bedrock().await.ok()
}

/// Has `profiles`, read while `change` isn't settled, say what they did
/// before it: rho counts the AWS login as signed in from when Bedrock is in
/// its config.
pub(super) fn not_yet(change: &ProviderChange, profiles: &mut Profiles) {
    if let (true, Profiles::Ready(profiles)) = (change.is_new(), profiles) {
        for profile in profiles.iter_mut().filter(|profile| is_aws_login(profile)) {
            profile.status = AuthStatus::SignedOut;
        }
    }
}

/// What to say of a login to Bedrock whose model list didn't come, as with
/// a region that isn't one.
pub(super) fn unlisted(refreshed: &[ModelListRefresh]) -> Option<Note> {
    refreshed.iter().find_map(|list| match &list.outcome {
        ModelRefreshOutcome::Failed { message } if list.provider == BEDROCK => {
            Some(Note::Unchecked(
                format!("Signed in, but Rho couldn't list its models: {message}").into(),
            ))
        }
        _ => None,
    })
}

/// What to say when the region and profile couldn't be put back.
pub(super) fn left(error: &DaemonError) -> Note {
    Note::Failed(format!("Couldn't put the region and profile back: {error}").into())
}

impl MachineAuths {
    /// Whether `auth` is one of Bedrock's profiles.
    fn is_bedrock(&self, auth: &str) -> bool {
        matches!(&self.profiles, Profiles::Ready(profiles) if profiles
            .iter()
            .any(|profile| profile.auth == auth && profile.provider == BEDROCK))
    }

    /// Whether the login under way is Bedrock's.
    pub(super) fn signs_in_to_bedrock(&self) -> bool {
        let auth = self.login.as_ref().and_then(Login::auth);
        auth.is_some_and(|auth| self.is_bedrock(auth))
    }
}

impl Auths {
    /// Bedrock's region and profile on `machine`, once read.
    pub(crate) fn bedrock(&self, machine: &MachineId) -> Option<&BedrockEntry> {
        self.entry(machine)?.bedrock.as_ref()
    }

    /// What sets `setup` on `machine`, if there is one to set.
    pub(super) fn setting(
        &self,
        machine: &MachineId,
        setup: Option<BedrockSetup>,
        cx: &mut Context<'_, Self>,
    ) -> Option<Setting> {
        let (setup, entry) = (setup?, self.entry(machine)?);
        let refused = entry.signs_in_to_bedrock() || entry.busy.iter().any(|b| entry.is_bedrock(b));
        Some(Setting {
            auths: cx.weak_entity(),
            machine: machine.clone(),
            daemon: entry.daemon.clone(),
            setup,
            refused,
            cx: cx.to_async(),
        })
    }

    /// Whether Bedrock's AWS login was made on `machine` since a turn last
    /// failed for want of it.
    pub(crate) fn aws_signed_in_since(&self, machine: &MachineId) -> bool {
        self.entry(machine)
            .is_some_and(|entry| entry.aws_signed_in_since)
    }

    /// A turn on `machine` failed for want of Bedrock's AWS login.
    pub(crate) fn aws_refused(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if let Some(entry) = self.entry_mut(machine) {
            entry.aws_signed_in_since = false;
            cx.notify();
        }
    }

    /// `machine` connected: puts back what a sign-in to Bedrock lost with
    /// its last connection left there.
    pub(super) fn put_back_lost(&self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.daemon(machine) else {
            return;
        };
        if !self.unsettled.contains_key(machine) {
            return;
        }
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            if put_back(&this, &daemon, &machine, cx).await.is_ok() {
                let _ = this.update(cx, |this, cx| this.refresh(&machine, cx));
            }
        })
        .detach();
    }

    /// Rho UI quits, which ends every sign-in under way.
    pub(super) fn put_back_all(
        &mut self,
        _: &mut Context<'_, Self>,
    ) -> impl Future<Output = ()> + use<> {
        let left = std::mem::take(&mut self.unsettled).into_iter();
        let undone = left.filter_map(|(machine, change)| Some((self.daemon(&machine)?, change)));
        let undone = undone.map(async |(daemon, change)| {
            let _ = daemon.undo_provider_change(&change).await;
        });
        let undone = join_all(undone.collect::<Vec<_>>());
        async {
            undone.await;
        }
    }
}
