//! Signing a machine in to AWS Bedrock. Its region and profile go to rho's
//! config before the sign-in, as rho signs in with what that holds, so a
//! sign-in that sets them has them put back unless it succeeds: as it
//! fails, is cancelled, or once a connection lost with it is back. As Rho UI
//! quits it tries too, in the little time GPUI gives; an entry that stays
//! has the next turn on it offer Sign in again.

use std::future::Future;

use futures::future::join_all;
use gpui_kit::{AsyncApp, Context, WeakEntity};
use rho_ui_core::{
    is_aws_login, AuthStatus, AuthSummary, BedrockEntry, BedrockSetup, Daemon, DaemonError,
    ModelListRefresh, ModelRefreshOutcome, ProviderChange, BEDROCK,
};

use super::{Auths, MachineAuths, Note, Profiles, Providers, ANOTHER_UNDER_WAY};
use crate::machines::MachineId;

/// How often a machine's AWS login was made from here. A turn that failed for
/// want of it needs it made while this is what it was then: rho can't tell
/// that the AWS CLI's session expired.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AwsSignIns(pub(super) usize);

/// What one sign-in to Bedrock does to a machine's config. One, or a
/// sign-out, runs at a time on a machine, so what is unsettled there is its
/// own.
pub(super) struct Setting {
    auths: WeakEntity<Auths>,
    machine: MachineId,
    daemon: Daemon,
    /// The region and profile it sets, unless it keeps what is set.
    setup: Option<BedrockSetup>,
    /// Whether another sign-in to Bedrock, or a sign-out, is under way.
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
            let _ = self.auths.update(&mut self.cx, |auths, _| {
                auths.unsettled.remove(&self.machine);
            });
        }
        done
    }

    async fn set(&mut self) -> Result<(), DaemonError> {
        // What an earlier sign-in couldn't put back.
        put_back(&self.auths, &self.daemon, &self.machine, &mut self.cx).await?;
        let Some(setup) = &self.setup else {
            return Ok(());
        };
        let Some(change) = self.daemon.plan_bedrock(setup).await? else {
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
        // Unless a sign-in put back the same, and set its own, meanwhile.
        let _ = auths.update(cx, |auths, _| {
            if auths.unsettled.get(machine) == Some(&change) {
                auths.unsettled.remove(machine);
            }
        });
    }
    Ok(())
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
    /// Whether `auth` is one of Bedrock's profiles, by either list: the
    /// other may not be read.
    pub(super) fn is_bedrock(&self, auth: &str) -> bool {
        let listed = matches!(&self.profiles, Profiles::Ready(profiles) if profiles
            .iter()
            .any(|profile| profile.auth == auth && profile.provider == BEDROCK));
        listed
            || matches!(&self.providers, Providers::Ready(providers) if providers
                .iter()
                .flat_map(|provider| &provider.methods)
                .any(|method| method.auth == auth && method.provider == BEDROCK))
    }

    /// Whether the login under way is Bedrock's.
    pub(super) fn signs_in_to_bedrock(&self) -> bool {
        self.login.as_ref().is_some_and(|login| login.to_bedrock)
    }
}

impl Auths {
    /// Bedrock's region and profile on `machine`, once read.
    pub(crate) fn bedrock(&self, machine: &MachineId) -> Option<&BedrockEntry> {
        self.entry(machine)?.bedrock.as_ref()
    }

    /// What signing `auth` in on `machine` does to its config, with
    /// `setup` to set, if it is one of Bedrock's profiles.
    pub(super) fn setting(
        &self,
        machine: &MachineId,
        auth: &str,
        setup: Option<BedrockSetup>,
        cx: &mut Context<'_, Self>,
    ) -> Option<Setting> {
        let entry = self.entry(machine)?;
        if !entry.is_bedrock(auth) {
            return None;
        }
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

    /// How often `machine`'s AWS login was made from here.
    pub(crate) fn aws_sign_ins(&self, machine: &MachineId) -> AwsSignIns {
        self.aws_sign_ins.get(machine).copied().unwrap_or_default()
    }

    /// `machine` connected: puts back what a sign-in to Bedrock lost with
    /// its last connection left there, then reads its sign-ins, which it
    /// changes.
    pub(super) fn put_back_lost(&self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.daemon(machine) else {
            return;
        };
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            // Tried again as it next connects, or signs in.
            let _ = put_back(&this, &daemon, &machine, cx).await;
            let _ = this.update(cx, |this, cx| this.refresh(&machine, cx));
        })
        .detach();
    }

    /// Rho UI quits, which ends every sign-in under way. GPUI waits 200 ms
    /// for this, enough for this machine's rho but not a far one's.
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
