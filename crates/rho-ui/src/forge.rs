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

use std::{collections::HashMap, path::PathBuf};

use gpui_kit::{App, Context, Entity, SharedString, Task};
use rho_ui_core::{ForgeKind, ForgeState, GhAccount, GhAuth, GhState, GhStatus, Host, ListedForge};

use crate::{folders::NoHost, machines::MachineId, pictures::Signing, workspaces::Workspaces};

/// The command that signs `gh` in to `host`, which a person runs in a
/// terminal, as it asks questions.
pub(crate) fn login_command(host: &str) -> String {
    format!("gh auth login --hostname {host}")
}

/// What a machine's daemon last said of its forges.
#[derive(Debug)]
pub(crate) enum Listing {
    Listed(Vec<ListedForge>),
    /// Its rho is from before it chose forges. It still reads pull
    /// requests with a `gh`, which signs their pictures.
    Older {
        gh: Option<OlderGh>,
    },
    /// The daemon couldn't say, in its own words.
    Failed(SharedString),
}

/// The `gh` a rho from before [`Listing::Listed`] finds.
#[derive(Debug)]
pub(crate) struct OlderGh {
    program: PathBuf,
    accounts: Vec<GhAccount>,
}

/// One machine's forges.
#[derive(Default)]
struct Entry {
    /// `None` until the daemon first answers.
    listing: Option<Listing>,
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

    /// Whether `machine`'s rho is from before it chose forges: it lists none
    /// and acts on no pull request.
    pub(crate) fn too_old(&self, machine: &MachineId, cx: &App) -> bool {
        let forges = self.workspaces.read(cx).forges(machine);
        matches!(forges, Err(NoHost::Older { .. }))
    }

    /// How `machine` signs in to `host` to fetch its pictures: with its
    /// `gh` that works, unless the forge refused that one's token. An adapter signs
    /// nothing. While a list runs, no sign-in so far may become one.
    pub(crate) fn signing(&self, machine: &MachineId, host: &str) -> Signing {
        let Some(listing) = self.listing(machine) else {
            return Signing::Checking;
        };
        let gh = match listing {
            Listing::Failed(_) => None,
            Listing::Older { gh } => gh
                .as_ref()
                .map(|gh| (gh.program.clone(), gh.accounts.as_slice())),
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
        let workspaces = self.workspaces.read(cx);
        let forges = workspaces.forges(machine);
        if matches!(forges, Err(NoHost::Unconnected)) {
            return;
        }
        let older = workspaces.host(machine).ok();
        let listed = machine.clone();
        let task = cx.spawn(async move |this, cx| {
            let listing = match (forges, older) {
                (Ok(host), _) => host.forges().await.map_or_else(
                    |why| Listing::Failed(why.to_string().into()),
                    Listing::Listed,
                ),
                (Err(_), Some(host)) => Listing::Older {
                    gh: older_gh(&host).await,
                },
                (Err(_), None) => Listing::Older { gh: None },
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(entry) = this.machines.get_mut(&listed) {
                    entry.listing = Some(listing);
                    entry.task = None;
                    cx.notify();
                }
            });
        });
        self.machines.entry(machine.clone()).or_default().task = Some(task);
        cx.notify();
    }
}

/// The working `gh` that `host`, whose rho is from before [`Host::forges`],
/// finds.
async fn older_gh(host: &Host) -> Option<OlderGh> {
    let Ok(GhStatus::Found {
        path,
        state: GhState::Ready { accounts, .. },
        ..
    }) = host.gh_status(None).await
    else {
        return None;
    };
    Some(OlderGh {
        program: PathBuf::from(path.as_str()),
        accounts,
    })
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
