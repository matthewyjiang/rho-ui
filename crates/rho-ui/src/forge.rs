//! The source control forges each machine's rho reads and acts on pull
//! requests through, such as GitHub through `gh`: which host each serves,
//! whether its program works, and the accounts it lists, which Settings →
//! Source control shows. The daemon chooses the forge for a pull request
//! by its host, so nothing here steers it: an action on one needs no
//! answer from here (see [`crate::pull_requests::PullRequests::act`]).
//!
//! A machine's forges are listed once something asks
//! ([`Forges::ensure_listed`]), again on Refresh, and afresh after its
//! daemon reconnects; never on a timer. What the last list said shows
//! while the next one runs, which takes up to a minute if a forge hangs.
//!
//! The pictures a forge's pages show are fetched through the daemon too
//! (see [`picture`]).

pub(crate) mod picture;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use gpui_kit::{App, Context, Entity, SharedString, Task, Window};
use rho_ui_core::{
    ExtensionEntry, ExtensionOrigin, ExtensionStatus, ExtensionsSetEnabledParams, ForgeKind,
    ForgeSource, ForgeState, GhAccount, GhAuth, ListedForge,
};

use crate::{
    failure, machines::MachineId, pictures::Signing, pull_requests, workspaces::Workspaces,
};

/// The command that signs `gh` in to `host`, which a person runs in a
/// terminal, as it asks questions.
pub(crate) fn login_command(host: &str) -> String {
    format!("gh auth login --hostname {host}")
}

/// What a machine's daemon last said of its forges.
#[derive(Debug)]
pub(crate) enum Listing {
    Listed(Vec<ListedForge>),
    /// The daemon couldn't say, in its own words.
    Failed(SharedString),
}

/// One machine's forges.
#[derive(Default)]
struct Entry {
    /// `None` until the daemon first answers.
    listing: Option<Listing>,
    /// The extensions that connect Git hosts, on or off, as read with
    /// [`Self::listing`].
    extensions: Vec<ExtensionEntry>,
    /// The hosts turned on or off since [`Self::listing`] was asked for.
    switched: HashSet<String>,
    /// The list under way.
    task: Option<Task<()>>,
}

/// Every machine's forges, as each last listed them.
pub(crate) struct Forges {
    /// How to reach each machine's daemon.
    workspaces: Entity<Workspaces>,
    machines: HashMap<MachineId, Entry>,
}

impl Forges {
    pub(crate) fn new(workspaces: Entity<Workspaces>) -> Self {
        Self {
            workspaces,
            machines: HashMap::new(),
        }
    }

    /// What `machine` last said of its forges; `None` until it answers.
    pub(crate) fn listing(&self, machine: &MachineId) -> Option<&Listing> {
        self.machines.get(machine)?.listing.as_ref()
    }

    /// Whether `machine` is being asked for its forges.
    pub(crate) fn is_listing(&self, machine: &MachineId) -> bool {
        let entry = self.machines.get(machine);
        entry.is_some_and(|entry| entry.task.is_some())
    }

    /// The extension `forge` of `machine` comes from, if one connects it.
    pub(crate) fn extension(
        &self,
        machine: &MachineId,
        forge: &ListedForge,
    ) -> Option<&ExtensionEntry> {
        let origin = match forge.source {
            ForgeSource::BuiltIn => ExtensionOrigin::BuiltIn,
            ForgeSource::Extension => ExtensionOrigin::User,
            _ => return None,
        };
        let mut all = self.machines.get(machine)?.extensions.iter();
        all.find(|it| {
            it.origin == origin
                && it.status == ExtensionStatus::Enabled
                && git_hosts(it).contains(&forge.host)
        })
    }

    /// The built-in extensions for Git hosts that are off on `machine`.
    pub(crate) fn turned_off(&self, machine: &MachineId) -> impl Iterator<Item = &ExtensionEntry> {
        let known = self.machines.get(machine);
        let all = known.into_iter().flat_map(|entry| &entry.extensions);
        all.filter(|it| {
            it.origin == ExtensionOrigin::BuiltIn && it.status == ExtensionStatus::Disabled
        })
    }

    /// The built-in extension that would serve `host` on `machine`, if it is
    /// off.
    pub(crate) fn turned_off_for(
        &self,
        machine: &MachineId,
        host: &str,
    ) -> Option<&ExtensionEntry> {
        let mut off = self.turned_off(machine);
        off.find(|it| git_hosts(it).iter().any(|its| its == host))
    }

    /// Turns the built-in `extension` on or off on `machine`, then lists its
    /// forges again. It is Rho's own code, so there is nothing to review.
    fn switch(
        &self,
        machine: &MachineId,
        extension: &ExtensionEntry,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<(), SharedString>> {
        let id = extension.id.clone();
        let params = match &extension.revision {
            Some(revision) if extension.status == ExtensionStatus::Disabled => {
                ExtensionsSetEnabledParams::enable(id, revision.clone())
            }
            _ => ExtensionsSetEnabledParams::disable(id),
        };
        let hosts = git_hosts(extension).to_vec();
        let Some(daemon) = self.workspaces.read(cx).daemon(machine).cloned() else {
            return Task::ready(Err(pull_requests::not_connected(machine)));
        };
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            let switched = daemon.set_extension_enabled(params).await;
            // Whatever came of it: the list says how the hosts are now.
            let _ = this.update(cx, |this, cx| {
                this.list(&machine, cx);
                if let Some(entry) = this.machines.get_mut(&machine) {
                    entry.switched.extend(hosts);
                }
            });
            switched.map(drop).map_err(|why| why.to_string().into())
        })
    }

    /// Whether `host` was turned on or off on `machine`, and the list that
    /// says how it now is still runs.
    pub(crate) fn checking(&self, machine: &MachineId, host: &str) -> bool {
        let entry = self.machines.get(machine);
        entry.is_some_and(|entry| entry.task.is_some() && entry.switched.contains(host))
    }

    /// The login that acts on `host` from `machine`, once its forge named
    /// one the forge didn't refuse.
    pub(crate) fn login(&self, machine: &MachineId, host: &str) -> Option<&str> {
        let Listing::Listed(forges) = self.listing(machine)? else {
            return None;
        };
        let forge = forges.iter().find(|forge| forge.host == host)?;
        active_account(&forge.accounts, host)
            .filter(|account| !is_refused(account) && !account.login.is_empty())
            .map(|account| account.login.as_str())
    }

    /// Whether `gh` serves `host` on `machine`, as it does GitHub alone.
    pub(crate) fn is_gh(&self, machine: &MachineId, host: &str) -> bool {
        let Some(Listing::Listed(forges)) = self.listing(machine) else {
            return false;
        };
        forges
            .iter()
            .any(|forge| forge.host == host && matches!(forge.kind, ForgeKind::Gh { .. }))
    }

    /// Whether `machine`'s rho listed a forge for `host`.
    pub(crate) fn serves(&self, machine: &MachineId, host: &str) -> bool {
        let Some(Listing::Listed(forges)) = self.listing(machine) else {
            return false;
        };
        forges.iter().any(|forge| forge.host == host)
    }

    /// How `machine` signs in to `host` to fetch its pictures: with its
    /// working `gh`, unless the forge refused that one's token. An adapter
    /// signs nothing. While a list runs, no sign-in so far may become one.
    pub(crate) fn signing(&self, machine: &MachineId, host: &str) -> Signing {
        let Some(listing) = self.listing(machine) else {
            return Signing::Checking;
        };
        let gh = match listing {
            Listing::Failed(_) => None,
            Listing::Listed(forges) => {
                let forge = forges.iter().find(|forge| forge.host == host);
                forge.and_then(|forge| match (&forge.kind, &forge.state) {
                    (
                        ForgeKind::Gh {
                            program: Some(program),
                            ..
                        },
                        ForgeState::Ready { .. },
                    ) => Some((PathBuf::from(program.as_str()), forge.accounts.as_slice())),
                    _ => None,
                })
            }
        };
        // One with no account listed may hold a token that names none, as
        // from `GH_ENTERPRISE_TOKEN`: rho fetches unsigned if it doesn't.
        match gh {
            Some((program, accounts))
                if !active_account(accounts, host).is_some_and(is_refused) =>
            {
                Signing::With(program)
            }
            _ if self.is_listing(machine) => Signing::Checking,
            _ => Signing::Without,
        }
    }

    /// Lists `machine`'s forges unless that was asked since it last
    /// connected. A machine that isn't connected waits.
    pub(crate) fn ensure_listed(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if !self.machines.contains_key(machine) {
            self.list(machine, cx);
        }
    }

    /// Lists `machine`'s forges again, as on Refresh, unless a list runs.
    pub(crate) fn list_again(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if !self.is_listing(machine) {
            self.list(machine, cx);
        }
    }

    /// Drops what is known of `machine`'s forges, as it reconnected or is
    /// gone; the next [`Self::ensure_listed`] lists them afresh.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if self.machines.remove(machine).is_some() {
            cx.notify();
        }
    }

    fn list(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.workspaces.read(cx).daemon(machine).cloned() else {
            return;
        };
        let listed = machine.clone();
        let task = cx.spawn(async move |this, cx| {
            let extensions = daemon.extensions().await;
            let listing = daemon.host().forges().await.map_or_else(
                |why| Listing::Failed(why.to_string().into()),
                Listing::Listed,
            );
            let _ = this.update(cx, |this, cx| {
                if let Some(entry) = this.machines.get_mut(&listed) {
                    entry.listing = Some(listing);
                    // If they can't be read now, those last read stand.
                    if let Ok(read) = extensions {
                        entry.extensions = read.entries;
                        entry.extensions.retain(|it| !git_hosts(it).is_empty());
                    }
                    entry.switched.clear();
                    entry.task = None;
                    cx.notify();
                }
            });
        });
        let entry = self.machines.entry(machine.clone()).or_default();
        entry.task = Some(task);
        cx.notify();
    }
}

/// Turns the built-in `extension` on or off on `machine`, whichever it
/// isn't, then runs `done`; or says why it couldn't.
pub(crate) fn switch(
    forges: &Entity<Forges>,
    machine: &MachineId,
    extension: &ExtensionEntry,
    done: impl FnOnce(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let turning = if extension.status == ExtensionStatus::Disabled {
        "on"
    } else {
        "off"
    };
    let title = format!("Couldn't turn {turning} {}", extension.display_name);
    let task = forges.update(cx, |forges, cx| forges.switch(machine, extension, cx));
    let handle = window.window_handle();
    cx.spawn(async move |cx| match task.await {
        Ok(()) => cx.update(done),
        Err(why) => {
            let _ = handle.update(cx, |_, window, cx| failure::tell(title, why, window, cx));
        }
    })
    .detach();
}

/// The Git hosts `extension` connects.
pub(crate) fn git_hosts(extension: &ExtensionEntry) -> &[String] {
    let definition = extension.definition.as_ref();
    definition.map_or(&[], |definition| &definition.git_hosts)
}

/// The account a forge uses on `host`; a host can hold several.
fn active_account<'a>(accounts: &'a [GhAccount], host: &str) -> Option<&'a GhAccount> {
    accounts
        .iter()
        .find(|account| account.active && account.host == host)
}

/// Whether the forge refused `account`'s token. One it couldn't be asked
/// about may work.
fn is_refused(account: &GhAccount) -> bool {
    matches!(account.auth, GhAuth::Refused { .. })
}
