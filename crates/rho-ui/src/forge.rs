//! The forges rho-ui reaches through their command-line tools, such as
//! GitHub through `gh`, on each machine: where the tool is, its version,
//! and the accounts it is signed in to, which Settings → Source control
//! shows. A machine's tools are checked once something asks
//! ([`Forges::ensure_checked`]), again on Refresh, and afresh after its
//! daemon reconnects; never on a timer.
//!
//! Each machine's daemon checks its CLIs, acts on a pull request with
//! one, and fetches the pictures a forge's pages show (see [`picture`]),
//! through its host calls (`rho/forge/*`), which know `gh` alone: another
//! CLI needs rho to serve it first, then a [`ForgeCli`] variant with what
//! its daemon says of it read in a module of its own, as [`gh`] has.
//!
//! Each machine's rho daemon reads pull requests, with a `gh` it finds on
//! its own; rho-ui only acts on one, through the CLI here, and signs in
//! with it to fetch the images in one's text, so the program Settings name
//! steers those alone.

mod gh;
pub(crate) mod picture;

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

use gpui_kit::{Context, Entity, SharedString, Task};
use rho_ui_core::Host;

use crate::{folders::NoHost, machines::MachineId, settings::Settings, workspaces::Workspaces};

/// A forge's command-line tool that rho-ui knows how to drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum ForgeCli {
    /// GitHub's CLI.
    Gh,
}

impl ForgeCli {
    /// Every CLI, in the order Settings lists them.
    pub(crate) const ALL: [ForgeCli; 1] = [ForgeCli::Gh];

    /// The program's usual name, which is also its key in the settings
    /// file and its part of element IDs.
    pub(crate) fn program(self) -> &'static str {
        match self {
            ForgeCli::Gh => "gh",
        }
    }

    /// The CLI named `program`, as the settings file writes it.
    pub(crate) fn from_program(program: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|cli| cli.program() == program)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            ForgeCli::Gh => "GitHub CLI",
        }
    }

    /// The forge it reaches.
    pub(crate) fn forge_name(self) -> &'static str {
        match self {
            ForgeCli::Gh => "GitHub",
        }
    }

    /// Where to get it.
    pub(crate) fn install_url(self) -> &'static str {
        match self {
            ForgeCli::Gh => "https://cli.github.com",
        }
    }

    /// The command that signs it in, to `host` or to the forge's own
    /// site, which a person runs in a terminal, as it asks questions.
    pub(crate) fn login_command(self, host: Option<&str>) -> String {
        match (self, host) {
            (ForgeCli::Gh, Some(host)) => format!("gh auth login --hostname {host}"),
            (ForgeCli::Gh, None) => "gh auth login".to_owned(),
        }
    }

    /// Checks it on the machine `host` works on, at `program`, as
    /// Settings name it: empty finds it there.
    ///
    /// # Errors
    ///
    /// Says why if the machine can't be asked.
    async fn check(self, host: Host, program: String) -> Result<CliProbe, String> {
        let program = (!program.is_empty()).then_some(program);
        match self {
            ForgeCli::Gh => {
                let status = host.gh_status(program).await;
                status.and_then(gh::probe).map_err(|why| why.to_string())
            }
        }
    }
}

/// The program of each CLI on one machine, as Settings → Source control
/// sets it: an absolute or `~/` path, or a name to find on the `PATH`. A
/// CLI with none is found on the machine: on its `PATH`, through the
/// login shell, or among mise's shims.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CliPaths(BTreeMap<ForgeCli, String>);

impl CliPaths {
    /// `cli`'s program; empty when none is set.
    pub(crate) fn get(&self, cli: ForgeCli) -> &str {
        self.0.get(&cli).map_or("", String::as_str)
    }

    /// Sets `cli`'s program; empty clears it.
    pub(crate) fn set(&mut self, cli: ForgeCli, path: String) {
        if path.is_empty() {
            self.0.remove(&cli);
        } else {
            self.0.insert(cli, path);
        }
    }

    /// Each CLI that has a program set, and its program.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (ForgeCli, &str)> {
        self.0.iter().map(|(cli, path)| (*cli, path.as_str()))
    }
}

/// What checking a CLI on a machine found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CliProbe {
    /// Not on the `PATH`, nor through the login shell, nor among mise's
    /// shims, and Settings name no program.
    Missing,
    /// Found, but it doesn't run or doesn't answer as rho-ui needs, and why.
    Broken {
        path: PathBuf,
        why: SharedString,
    },
    Found(CliStatus),
}

/// A CLI that runs, and what it says of itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CliStatus {
    pub(crate) path: PathBuf,
    /// Its version, such as `2.99.0`.
    pub(crate) version: SharedString,
    /// Every account it knows, on every host.
    pub(crate) accounts: Vec<Account>,
}

/// An account a CLI is signed in to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Account {
    /// Such as `github.com`.
    pub(crate) host: SharedString,
    /// Empty when the forge refused the token, as it then can't say whose
    /// it was.
    pub(crate) login: SharedString,
    /// Whether the CLI uses this account for its host; a host can hold
    /// several.
    pub(crate) active: bool,
    pub(crate) auth: AuthState,
    /// How it clones: `ssh` or `https`.
    pub(crate) git_protocol: Option<SharedString>,
    pub(crate) token_source: Option<TokenSource>,
    pub(crate) scopes: Option<SharedString>,
}

/// Where an account's token comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TokenSource {
    /// An environment variable, such as `GH_TOKEN`. Signing in again can't
    /// replace its token, as the CLI prefers the variable.
    Variable(SharedString),
    /// The desktop's keyring.
    Keyring,
    /// A file, such as gh's `hosts.yml`.
    File(SharedString),
}

/// Whether an account's token works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AuthState {
    SignedIn,
    /// The forge refused it, and why: signing in again would help.
    Refused(SharedString),
    /// The forge couldn't be asked, as when the network is down, and why:
    /// the token may be fine.
    Unreachable(SharedString),
}

/// Where a CLI's check on a machine stands.
#[derive(Debug)]
pub(crate) enum Check {
    Checking,
    Done(CliProbe),
    /// The check couldn't run on the machine, in its daemon's words.
    Failed(SharedString),
}

/// One CLI's check on one machine.
struct Entry {
    check: Check,
    /// The check under way; a newer one replaces it.
    _task: Task<()>,
}

/// Every CLI checked on every machine so far.
pub(crate) struct Forges {
    /// How to reach each machine's daemon.
    workspaces: Entity<Workspaces>,
    entries: HashMap<(MachineId, ForgeCli), Entry>,
}

impl Forges {
    pub(crate) fn new(workspaces: Entity<Workspaces>) -> Self {
        Self {
            workspaces,
            entries: HashMap::new(),
        }
    }

    /// Where `cli`'s check on `machine` stands; `None` before one starts.
    pub(crate) fn check(&self, machine: &MachineId, cli: ForgeCli) -> Option<&Check> {
        let key = (machine.clone(), cli);
        self.entries.get(&key).map(|entry| &entry.check)
    }

    /// Checks each CLI on `machine` that hasn't been since it last
    /// connected. A machine that isn't connected waits.
    pub(crate) fn ensure_checked(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        for cli in ForgeCli::ALL {
            if !self.entries.contains_key(&(machine.clone(), cli)) {
                self.start(machine, cli, cx);
            }
        }
    }

    /// Checks every CLI on `machine` again, as on Refresh or after its
    /// program changed in Settings.
    pub(crate) fn recheck(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        for cli in ForgeCli::ALL {
            self.start(machine, cli, cx);
        }
    }

    /// Drops what is known of `machine`'s CLIs, as it reconnected or is
    /// gone; the next [`Self::ensure_checked`] checks them afresh.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let before = self.entries.len();
        self.entries.retain(|(known, _), _| known != machine);
        if self.entries.len() != before {
            cx.notify();
        }
    }

    fn start(&mut self, machine: &MachineId, cli: ForgeCli, cx: &mut Context<'_, Self>) {
        let host = match self.workspaces.read(cx).host(machine) {
            Ok(host) => Ok(host),
            Err(NoHost::Unconnected) => return,
            Err(older @ NoHost::Older { .. }) => Err(older.to_string()),
        };
        let program = cx.global::<Settings>().cli_path(machine, cli).to_owned();
        let key = (machine.clone(), cli);
        let task = cx.spawn({
            let key = key.clone();
            async move |this, cx| {
                let probe = match host {
                    Ok(host) => cli.check(host, program).await,
                    Err(why) => Err(why),
                };
                let check = match probe {
                    Ok(probe) => Check::Done(probe),
                    Err(why) => Check::Failed(why.into()),
                };
                let _ = this.update(cx, |this, cx| {
                    if let Some(entry) = this.entries.get_mut(&key) {
                        entry.check = check;
                        cx.notify();
                    }
                });
            }
        });
        self.entries.insert(
            key,
            Entry {
                check: Check::Checking,
                _task: task,
            },
        );
        cx.notify();
    }
}
