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
//! Each list first reads the entries of the machine's `config.toml`, which
//! Settings edits ([`Forges::save`], [`Forges::remove`]) and reads again as
//! it opens ([`Forges::follow_config`]), as a hand edit tells nobody. Rho
//! tells only whether the whole file loads, once a request has it read the
//! file, as Settings opening or a list does; a change of that lists the
//! forges again.
//!
//! The pictures a forge's pages show are fetched through the daemon too
//! (see [`picture`]).

pub(crate) mod picture;

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::PathBuf,
};

use gpui_kit::{App, Context, Entity, SharedString, Subscription, Task, Window};
use rho_ui_core::{
    forge_host, Daemon, ExtensionEntry, ExtensionOrigin, ExtensionStatus,
    ExtensionsSetEnabledParams, ForgeDraft, ForgeEditError, ForgeKind, ForgeSource, ForgeState,
    GhAccount, GhAuth, ListedForge, TableEntry,
};

use crate::{
    configured::Unsaved,
    failure,
    machines::MachineId,
    pictures::Signing,
    pull_requests,
    rho_settings::{Loaded, RhoSettings},
    workspaces::Workspaces,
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

/// The entries of a machine's `config.toml`, or why they can't be read.
type Entries = Result<Vec<TableEntry>, SharedString>;

/// Whether a machine's `config.toml` loads, or what is wrong with it.
type Loads = Result<(), SharedString>;

/// One machine's forges.
#[derive(Default)]
struct Entry {
    /// `None` until the daemon first answers.
    listing: Option<Listing>,
    /// The entries of its `config.toml`, as last read, or why they can't
    /// be; `None` until the first read.
    entries: Option<Entries>,
    /// The extensions that connect Git hosts, on or off, as read with
    /// [`Self::listing`].
    extensions: Vec<ExtensionEntry>,
    /// The hosts whose entries were saved here, or changed by hand, since
    /// [`Self::listing`] was asked for.
    edited: HashSet<String>,
    /// The list under way.
    task: Option<Task<()>>,
    /// Whether that list has yet to read [`Self::entries`].
    task_reads: bool,
    /// The read of [`Self::entries`] alone under way.
    reading: Option<Task<()>>,
    /// Whether `config.toml` loaded as [`Self::listing`] was asked for, by
    /// [`Forges::loads`].
    loads: Option<Loads>,
}

/// Every machine's forges, as each last listed them.
pub(crate) struct Forges {
    /// How to reach each machine's daemon.
    workspaces: Entity<Workspaces>,
    /// Says whether each machine's `config.toml` loads.
    settings: Entity<RhoSettings>,
    machines: HashMap<MachineId, Entry>,
    _settings_changes: Subscription,
}

impl Forges {
    pub(crate) fn new(
        workspaces: Entity<Workspaces>,
        settings: Entity<RhoSettings>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        Self {
            workspaces,
            _settings_changes: cx.observe(&settings, |this, _, cx| this.follow_loading(cx)),
            settings,
            machines: HashMap::new(),
        }
    }

    /// Whether `machine`'s `config.toml` loads, or what is wrong with it, a
    /// line each; `None` while its settings aren't read. While it doesn't,
    /// rho goes on with the forges that last loaded, not the file's.
    pub(crate) fn loads(&self, machine: &MachineId, cx: &App) -> Option<Loads> {
        let Some(Loaded::Ready(settings)) = self.settings.read(cx).loaded(machine) else {
            return None;
        };
        let wrong: Vec<_> = settings
            .errors()
            .iter()
            .map(|error| match &error.key {
                // Its value may be a secret, and is no forge's.
                Some(key) if !key.as_str().starts_with("forges") => {
                    format!("Rho can't use `{key}`. Search Settings for it to see why.")
                }
                _ => without_source(&error.message),
            })
            .collect();
        Some(if wrong.is_empty() {
            Ok(())
        } else {
            Err(wrong.join("\n").into())
        })
    }

    /// Lists again the forges of each machine whose `config.toml` stopped
    /// loading, loads again, or has something else wrong since they were
    /// last listed.
    fn follow_loading(&mut self, cx: &mut Context<'_, Self>) {
        let mut turned = Vec::new();
        for machine in self.machines.keys().cloned().collect::<Vec<_>>() {
            let loads = self.loads(&machine, cx);
            let Some(entry) = self.machines.get_mut(&machine) else {
                continue;
            };
            if loads.is_none() || entry.loads == loads {
                continue;
            }
            // The first word of it is no change: the list had rho read the
            // file.
            if entry.loads.is_some() {
                turned.push(machine);
            }
            entry.loads = loads;
        }
        for machine in turned {
            self.list(&machine, cx);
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

    /// The entries of `machine`'s `config.toml`, none until they are read.
    ///
    /// # Errors
    ///
    /// Why they can't be read.
    pub(crate) fn entries(&self, machine: &MachineId) -> Result<&[TableEntry], &SharedString> {
        let entry = self.machines.get(machine);
        match entry.and_then(|entry| entry.entries.as_ref()) {
            Some(Ok(entries)) => Ok(entries),
            Some(Err(why)) => Err(why),
            None => Ok(&[]),
        }
    }

    /// Whether `machine`'s rho last served `host` as `config.toml` sets it.
    /// It goes on without an entry of a file it can't use, though it may
    /// still list the host, as one its `gh` is signed in to.
    pub(crate) fn uses_entry(&self, machine: &MachineId, host: &str) -> bool {
        let Some(Listing::Listed(forges)) = self.listing(machine) else {
            return false;
        };
        let forge = forges.iter().find(|forge| forge.host == host);
        forge.is_some_and(|forge| forge.source == ForgeSource::Config)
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
        let switched = self.edit(machine, hosts, cx, async move |daemon: Daemon| {
            let switched = daemon.set_extension_enabled(params).await;
            switched.map(drop).map_err(ForgeEditError::Daemon)
        });
        let Some(switched) = switched else {
            return Task::ready(Err(pull_requests::not_connected(machine)));
        };
        cx.spawn(async move |_, _| switched.await.map_err(|why| said(&why)))
    }

    /// Whether `host`'s entry on `machine` was edited, and the list
    /// that says how it now is still runs.
    pub(crate) fn checking(&self, machine: &MachineId, host: &str) -> bool {
        let entry = self.machines.get(machine);
        entry.is_some_and(|entry| entry.task.is_some() && entry.edited.contains(host))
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

    /// Reads the entries of `machine`'s `config.toml` again, and lists its
    /// forges again if they changed.
    pub(crate) fn follow_config(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.ensure_listed(machine, cx);
        let Some(daemon) = self.workspaces.read(cx).daemon(machine).cloned() else {
            return;
        };
        // Else the list under way is about to read them.
        let entry = self.machines.get_mut(machine);
        let Some(entry) = entry.filter(|entry| !entry.task_reads) else {
            return;
        };
        let read = machine.clone();
        entry.reading = Some(cx.spawn(async move |this, cx| {
            let entries = read_entries(&daemon).await;
            let _ = this.update(cx, |this, cx| {
                let Some(known) = this.machines.get(&read) else {
                    return;
                };
                if known.entries.as_ref() != Some(&entries) {
                    // In place of one under way, which predates the change.
                    this.list(&read, cx);
                }
            });
        }));
    }

    /// Writes `draft` to `machine`'s `config.toml`, for the dialog a person
    /// saved it in, then lists its forges again, which says whether it
    /// works. `None`, sending nothing, while it isn't connected.
    pub(crate) fn save(
        &self,
        machine: &MachineId,
        draft: ForgeDraft,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<(), ForgeEditError>>> {
        let mut hosts = vec![forge_host(&draft.host)];
        hosts.extend(draft.origin().map(|entry| entry.key.clone()));
        self.edit(machine, hosts, cx, async move |daemon: Daemon| {
            daemon.save_forge(&draft).await
        })
    }

    /// Reads the entries of `machine`'s `config.toml`, to find out what
    /// became of a save. `None` while it isn't connected.
    pub(crate) fn read_entries(
        &self,
        machine: &MachineId,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Entries>> {
        let daemon = self.workspaces.read(cx).daemon(machine)?.clone();
        Some(cx.spawn(async move |_, _| read_entries(&daemon).await))
    }

    /// Takes `entry`, as the page showed it, out of `machine`'s `config.toml`, then
    /// lists its forges again.
    pub(crate) fn remove(
        &self,
        machine: &MachineId,
        entry: TableEntry,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<(), SharedString>> {
        let hosts = vec![entry.key.clone()];
        let removed = self.edit(machine, hosts, cx, async move |daemon: Daemon| {
            daemon.remove_forge(&entry).await
        });
        let Some(removed) = removed else {
            return Task::ready(Err(pull_requests::not_connected(machine)));
        };
        cx.spawn(async move |_, _| removed.await.map_err(|why| said(&why)))
    }

    /// Runs `edit`, of the entries of `hosts`, on `machine`'s daemon, then
    /// lists its forges again, whatever came of it: one refused since the
    /// file changed shows what it holds now. `None` while the machine isn't
    /// connected.
    fn edit<F>(
        &self,
        machine: &MachineId,
        hosts: Vec<String>,
        cx: &mut Context<'_, Self>,
        edit: impl FnOnce(Daemon) -> F + 'static,
    ) -> Option<Task<Result<(), ForgeEditError>>>
    where
        F: Future<Output = Result<(), ForgeEditError>> + 'static,
    {
        let daemon = self.workspaces.read(cx).daemon(machine)?.clone();
        let machine = machine.clone();
        Some(cx.spawn(async move |this, cx| {
            let edited = edit(daemon).await;
            let _ = this.update(cx, |this, cx| {
                this.list(&machine, cx);
                if let Some(entry) = this.machines.get_mut(&machine) {
                    entry.edited.extend(hosts);
                }
            });
            edited
        }))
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
            let (entries, extensions) = futures::join!(read_entries(&daemon), daemon.extensions());
            let _ = this.update(cx, |this, cx| {
                if let Some(entry) = this.machines.get_mut(&listed) {
                    if let (Some(Ok(old)), Ok(new)) = (&entry.entries, &entries) {
                        entry.edited.extend(changed_hosts(old, new));
                    }
                    entry.entries = Some(entries);
                    entry.task_reads = false;
                    cx.notify();
                }
            });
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
                    entry.edited.clear();
                    entry.task = None;
                    cx.notify();
                }
            });
        });
        let loads = self.loads(machine, cx);
        let entry = self.machines.entry(machine.clone()).or_default();
        entry.task = Some(task);
        entry.task_reads = true;
        // It would compare what it read with this list's newer entries.
        entry.reading = None;
        entry.loads = loads;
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

/// The hosts whose entries differ between `old` and `new`, or are in one
/// alone.
fn changed_hosts<'a>(
    old: &'a [TableEntry],
    new: &'a [TableEntry],
) -> impl Iterator<Item = String> + 'a {
    let gone_or_changed = old.iter().filter(|entry| !new.contains(entry));
    let added_or_changed = new.iter().filter(|entry| !old.contains(entry));
    gone_or_changed
        .chain(added_or_changed)
        .map(|entry| entry.key.clone())
}

async fn read_entries(daemon: &Daemon) -> Entries {
    let read = daemon.forge_entries().await;
    read.map_err(|why| said(&why))
}

/// Why a forge's entry wasn't read or changed, as the page says it.
fn said(why: &ForgeEditError) -> SharedString {
    without_source(&why.to_string()).into()
}

impl From<ForgeEditError> for Unsaved {
    fn from(error: ForgeEditError) -> Self {
        match error {
            ForgeEditError::Daemon(error) if error.lost_answer() => Self::Unanswered,
            error => Self::Refused(said(&error)),
        }
    }
}

/// `why` a TOML file doesn't parse, without the line of the file it quotes
/// (`12 | token = "…`), which may hold a secret.
fn without_source(why: &str) -> String {
    let is_quote = |line: &&str| {
        let line = line
            .trim_start()
            .trim_start_matches(|it: char| it.is_ascii_digit());
        line.trim_start().starts_with('|')
    };
    let kept: Vec<_> = why.lines().filter(|line| !is_quote(line)).collect();
    kept.join("\n")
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

#[cfg(test)]
mod tests {
    use super::without_source;

    /// The line of `config.toml` a parse error quotes may hold a token.
    #[test]
    fn a_parse_error_keeps_its_place_and_not_its_line() {
        let why = "TOML parse error at line 12, column 9\n   |\n12 | token = \"abc\n   |         ^\ninvalid basic string\n";
        assert_eq!(
            without_source(why),
            "TOML parse error at line 12, column 9\ninvalid basic string"
        );
        let plain = "a forge has either `gh` or `command`, and not both";
        assert_eq!(without_source(plain), plain);
    }
}
