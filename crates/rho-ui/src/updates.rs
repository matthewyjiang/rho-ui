//! Updates: rho-ui's own and each machine's Rho, in one list
//! ([`Updates::rows`]), summed up in the one entry the sidebar's footer
//! shows for them ([`Updates::entry`]) and listed in the Updates dialog
//! ([`dialog`]), opened from that entry and from Settings → About.
//!
//! Update installs what the user left checked as one run: rho-ui's own
//! update and `rho update` on each machine, together. Each Rho restarts
//! into its update by itself once nothing would be cut short, and rho-ui
//! connects again ([`crate::app`]). rho-ui restarts into its own last, once
//! every install ended, after a countdown the user can stop. The countdown
//! waits for what the restart would cut short ([`Hold`]).

mod dialog;
mod update_rho;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    spinner::Spinner,
    tag::Tag,
    ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    assets::IconName as Lucide, div, AnyElement, App, Context, Entity, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Subscription, Task, Window,
};
use rho_ui_core::{server::wire::Check, OfferState};
use web_time::Instant;

use crate::design::{space, IconLine, TOOL};
use crate::{
    app_update::{AppUpdate, Restart, Server},
    design::{OnIconLine as _, Pill as _},
    machines::{self, fit, Fit, MachineId, MachineStatus, Machines},
    rho_install::{Change, Installs, Offer},
};

pub(crate) use dialog::{open, open_on, when_tasks_end};
use update_rho::Remedy;
pub(crate) use update_rho::{control_name, AppUpdates, UpdateRho};

/// How long rho-ui counts down before it restarts into its own update, so
/// the restart never comes as a surprise: the length the user chose on the
/// mockup of this flow.
pub(crate) const RESTART_COUNTDOWN: Duration = Duration::from_secs(5);

/// How long the footer says "Up to date" after a run: as long as GPUI Kit
/// shows a notification (`gpui-component` 1.2.0, `DEFAULT_NOTIFICATION_TIMEOUT`).
const DONE_SHOWN: Duration = Duration::from_secs(5);

/// How often it looks whether the countdown has ended, or what holds it
/// has.
const TICK: Duration = Duration::from_secs(1);

/// What a restart of rho-ui would cut short: its sessions run on in Rho,
/// and typed messages come back. The worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Hold {
    /// A page's messages: the update can't read where its tab keeps them.
    Messages,
    /// A page's files, which its tab can't keep.
    Files,
    /// Typed text that would be lost, or is being saved ([`crate::typed`]).
    Text,
    /// A message's files are uploading.
    Upload,
    /// A message waits to go, and would come back unsent.
    Message,
    /// A side chat works, waits on the user or holds a message: it wouldn't
    /// come back.
    SideChat,
    /// A page downloads a file, over the connection that ends.
    Download,
    /// A sign-in under way in a page, which ends with its connection.
    SignIn,
    /// A machine is being added, and isn't saved yet.
    Machine,
    /// Rho is being updated or installed on a machine: how that ends would
    /// show nowhere.
    Rho,
    /// Something of these in another tab.
    OtherTab,
}

/// Says what holds the restart, if anything does.
type Holds = Box<dyn Fn(&mut App) -> Option<Hold>>;
/// Says it of the desktop app, for a view to ask as it draws.
type Work = Box<dyn Fn(&App) -> Option<Hold>>;

/// What a row is about.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Item {
    /// rho-ui itself.
    App,
    /// The Rho on a machine.
    Rho(MachineId),
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) item: Item,
    /// The version it runs, as far as known.
    pub(crate) from: Option<SharedString>,
    /// The version an update brings, as far as known.
    pub(crate) to: Option<SharedString>,
    pub(crate) state: RowState,
}

/// How a row's update is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowState {
    /// An update is out, which the next run installs unless left out.
    Available,
    /// A newer Rho is out, which `command` installs in a terminal.
    InTerminal { command: SharedString },
    /// Installing.
    Installing,
    /// Installed, and its daemon, or `rho-ui serve`, restarting into it.
    Restarting,
    /// rho-ui: installed, waiting to restart into it.
    Installed,
    /// Installed, and its daemon, or `rho-ui serve`, restarts into it once
    /// `tasks` end.
    Waits { tasks: u64 },
    /// Updated in the last run.
    Done,
    /// The update failed; why, in the script's or rho's words.
    Failed {
        why: SharedString,
        /// The shell command that puts the version before back, if it isn't.
        command: Option<SharedString>,
    },
    /// Its daemon, or `rho-ui serve`, didn't come back from a restart; why.
    NotBack { why: SharedString },
    /// Rho: its daemon is older than rho-ui, so it doesn't connect, until
    /// `fix`.
    Older { fix: OlderFix },
    /// Rho: its daemon is newer than rho-ui, so it doesn't connect.
    Newer,
    /// Rho: connected, but older than this rho-ui needs ([`Fit::Older`]),
    /// with no update known to be out. `installed` is the Rho a restart
    /// would run instead, if that is new enough.
    Behind { installed: Option<SharedString> },
    /// Rho: connected, but the check for a newer one failed.
    CheckFailed,
    /// Rho: the machine can't be reached.
    Unreachable,
}

/// What makes a daemon older than rho-ui connect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OlderFix {
    /// Rho's update, which is out.
    Update,
    /// A restart, which runs the newer Rho installed there.
    Restart,
    /// An update rho-ui can't run, as none is known to be out.
    ByHand,
}

impl RowState {
    /// Whether the user has to act: an update failed, or Rho there doesn't
    /// connect after it.
    pub(crate) fn needs_you(&self) -> bool {
        matches!(
            self,
            Self::Failed { .. } | Self::NotBack { .. } | Self::Older { .. } | Self::Newer
        )
    }

    /// Whether work on it is under way.
    pub(crate) fn busy(&self) -> bool {
        matches!(self, Self::Installing | Self::Restarting)
    }
}

/// What the footer's one entry says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// rho-ui restarts into its update in `seconds`.
    Restarting { seconds: u64 },
    /// rho-ui restarts into its update once what holds it ends.
    Held(Hold),
    /// `rho-ui serve` restarts into its update now.
    RestartingNow,
    /// The run is on its `at`th of `of` updates, `on` the one named.
    Updating {
        at: usize,
        of: usize,
        on: SharedString,
    },
    /// Rows the user has to act on: `count`, all of them Rho if `machines`,
    /// and the one's name if one.
    NeedYou {
        count: usize,
        machines: bool,
        one: SharedString,
    },
    /// rho-ui is installed, and the user said Not now to its restart.
    RestartToFinish,
    /// `count` updates are out.
    Available { count: usize },
    /// Rho on `count` machines is older than rho-ui needs, `one` of them if
    /// one, where a restart is enough if `restart`.
    Behind {
        count: usize,
        one: SharedString,
        restart: bool,
    },
    /// Rho on `count` machines restarts into its update once their tasks
    /// end: `tasks` of them on `one`, if one.
    Waiting {
        count: usize,
        one: SharedString,
        tasks: u64,
    },
    /// The last run ended, and everything is up to date.
    UpToDate,
}

impl Entry {
    /// What it says.
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Restarting { seconds } => format!("Restarting Rho UI in {seconds} s"),
            Self::Held(Hold::Messages) => "Restarts after you send".to_owned(),
            Self::Held(Hold::Files) => "Restarts after your files go".to_owned(),
            Self::Held(Hold::Text) => "Restarts after you send or save".to_owned(),
            Self::Held(Hold::Download) => "Restarts after a download".to_owned(),
            Self::Held(Hold::SignIn) => "Restarts after a sign-in".to_owned(),
            Self::Held(Hold::Machine) => "Restarts after a change to your machines".to_owned(),
            Self::Held(Hold::Rho) => "Restarts after Rho installs".to_owned(),
            Self::Held(Hold::OtherTab) => "Restarts after another tab".to_owned(),
            Self::RestartingNow => "Restarting Rho UI".to_owned(),
            Self::Held(Hold::Upload) => "Restarts after an upload".to_owned(),
            Self::Held(Hold::Message) => "Restarts after a message goes".to_owned(),
            Self::Held(Hold::SideChat) => "Restarts after a side chat".to_owned(),
            Self::Updating { at, of, .. } => format!("Updating · {at} of {of}"),
            Self::NeedYou { count: 1, one, .. } => format!("{one} needs you"),
            Self::NeedYou {
                count,
                machines: true,
                ..
            } => format!("{count} machines need you"),
            Self::NeedYou { count, .. } => format!("{count} updates need you"),
            Self::RestartToFinish => "Restart Rho UI to finish".to_owned(),
            Self::Available { .. } => "Updates available".to_owned(),
            Self::Behind {
                count: 1,
                one,
                restart: true,
            } => format!("{one} needs a restart"),
            Self::Behind { count: 1, one, .. } => format!("{one} needs an update"),
            Self::Behind { count, .. } => format!("Rho is behind on {count} machines"),
            Self::Waiting {
                count: 1,
                one,
                tasks: 1,
            } => format!("{one} updates after 1 task"),
            Self::Waiting {
                count: 1,
                one,
                tasks,
            } => format!("{one} updates after {tasks} tasks"),
            Self::Waiting { count, .. } => format!("{count} updates wait for tasks"),
            Self::UpToDate => "Up to date".to_owned(),
        }
    }

    /// Its icon; `None` for work under way, which a spinner shows.
    pub(crate) fn icon(&self) -> Option<Lucide> {
        match self {
            Self::Restarting { .. } | Self::RestartingNow | Self::Updating { .. } => None,
            Self::NeedYou { .. } => Some(Lucide::TriangleAlert),
            Self::RestartToFinish => Some(Lucide::RotateCw),
            Self::Available { .. } | Self::Behind { .. } => Some(Lucide::CircleArrowUp),
            Self::Waiting { .. } | Self::Held(_) => Some(Lucide::Clock),
            Self::UpToDate => Some(Lucide::CircleCheck),
        }
    }
}

/// The footer's entry for `entry`, which opens the Updates dialog: its
/// icon, what it says, then at its end how many updates are out, or which
/// one a run is on.
pub(crate) fn render_entry(
    updates: &Entity<Updates>,
    machines: &Entity<Machines>,
    entry: &Entry,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let line = IconLine::of(gpui_kit::rems(0.75), window, cx);
    let color = match entry {
        Entry::NeedYou { .. } => theme.warning,
        Entry::UpToDate => theme.success,
        _ => theme.foreground,
    };
    let icon = match entry.icon() {
        Some(icon) => Icon::new(icon).xsmall().flex_shrink_0().into_any_element(),
        None => Spinner::new().xsmall().into_any_element(),
    };
    let end = match entry {
        Entry::Available { count } => Some(
            Tag::secondary()
                .pill(theme)
                .child(count.to_string())
                .into_any_element(),
        ),
        Entry::Updating { on, .. } => Some(
            div()
                .flex_shrink_0()
                .text_color(theme.muted_foreground)
                .on_icon_line(line)
                .child(on.clone())
                .into_any_element(),
        ),
        _ => None,
    };
    let (updates, machines) = (updates.clone(), machines.clone());
    Button::new("updates-entry")
        .ghost()
        .with_size(TOOL)
        .w_full()
        .justify_start()
        .accessibility_label(entry.text())
        .child(
            h_flex()
                .w_full()
                .gap(space::SIBLING)
                .text_color(color)
                .child(icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .on_icon_line(line)
                        .child(entry.text()),
                )
                .children(end),
        )
        .on_click(move |_, window, cx| open(&updates, &machines, window, cx))
        .into_any_element()
}

/// Where the updates are, which the footer's entry and the dialog follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Updates are out: the user picks which to install.
    Choosing,
    /// Something is installing or restarting.
    Running,
    /// `rho-ui serve` alone is restarting.
    Restarting,
    /// rho-ui restarts into its update in this many seconds.
    Countdown(u64),
    /// rho-ui restarts into its update once what holds it ends.
    Held(Hold),
    /// Nothing is under way or out to install.
    Settled,
}

/// What the next run would update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Chosen {
    /// How many rows.
    pub(crate) count: usize,
    /// Whether rho-ui is among them.
    pub(crate) app: bool,
    /// Whether a Rho is.
    pub(crate) rho: bool,
}

/// rho-ui's update on offer and the Rho it needs: the machines below it
/// update with it, as one set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Together {
    /// The rho-ui on offer.
    pub(crate) app: SharedString,
    /// The Rho it needs, the one it was built against.
    pub(crate) needs: semver::Version,
    /// Each machine whose Rho rho-ui updates with it, out to choose or in
    /// its run, and is older than that: the version it runs.
    pub(crate) rho: BTreeMap<MachineId, semver::Version>,
    /// The machines whose newest Rho out, as their checks said, is still
    /// older.
    pub(crate) short: Vec<MachineId>,
}

impl Together {
    /// Whether `item` is a Rho that updates with rho-ui.
    pub(crate) fn includes(&self, item: &Item) -> bool {
        matches!(item, Item::Rho(machine) if self.rho.contains_key(machine))
    }

    /// Whether any Rho updates with rho-ui, so the dialog groups them.
    pub(crate) fn grouped(&self) -> bool {
        !self.rho.is_empty()
    }
}

/// Where a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Installing, or held by a row of it that needs the user, until that
    /// row is fixed.
    Running,
    /// Every install ended: rho-ui restarts into its own at this instant.
    Countdown(Instant),
    /// Every install ended, and the countdown waits for this to end.
    Held(Hold),
    /// The user said Not now to the countdown: rho-ui restarts when asked.
    PutOff,
    /// A run without rho-ui ended; the footer says so until this instant.
    Done(Instant),
}

/// What a run updates: rho-ui if `app`, and the Rho on each machine of
/// `rho`, from the version it ran to the one it updates to.
#[derive(Debug)]
struct Run {
    app: bool,
    rho: BTreeMap<MachineId, (Option<SharedString>, Option<SharedString>)>,
    stage: Stage,
}

impl Run {
    fn new() -> Self {
        Self {
            app: false,
            rho: BTreeMap::new(),
            stage: Stage::Running,
        }
    }

    fn includes(&self, item: &Item) -> bool {
        match item {
            Item::App => self.app,
            Item::Rho(machine) => self.rho.contains_key(machine),
        }
    }

    /// Whether more may join it: not once rho-ui's restart was put off,
    /// or a run without rho-ui ended.
    fn open(&self) -> bool {
        matches!(
            self.stage,
            Stage::Running | Stage::Countdown(_) | Stage::Held(_)
        )
    }
}

/// Why the server of this page isn't back from its restart, on the machine
/// `label`. One started by hand has a new key, so this page's address is
/// no good there.
fn not_back(label: &str) -> String {
    let on = if label == machines::LOCAL {
        "its computer"
    } else {
        label
    };
    format!(
        "rho-ui serve didn't come back after its update. Start it again on {on}, then open the \
         address it prints."
    )
}

/// The updates, with what the user chose of them, and the run under way.
pub(crate) struct Updates {
    app_update: Entity<AppUpdate>,
    installs: Entity<Installs>,
    machines: Entity<Machines>,
    /// The rows the user left out of the next run.
    left_out: BTreeSet<Item>,
    /// The last run, under way or ended; the next replaces it.
    run: Option<Run>,
    /// The row whose Restart now asks first.
    confirming: Option<Item>,
    /// The rows whose failure shows what was said.
    details: BTreeSet<Item>,
    /// Counts down to rho-ui's restart, or to the end of "Up to date".
    timer: Task<()>,
    /// What holds the countdown; see [`Self::wait_while`].
    holds: Holds,
    work: Work,
    _subscriptions: [Subscription; 3],
}

impl Updates {
    pub(crate) fn new(
        app_update: Entity<AppUpdate>,
        installs: Entity<Installs>,
        machines: Entity<Machines>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let subscriptions = [
            cx.observe(&app_update, |this, _, cx| this.advance(cx)),
            cx.observe(&installs, |this, _, cx| this.advance(cx)),
            cx.observe(&machines, |this, _, cx| this.advance(cx)),
        ];
        Self {
            app_update,
            installs,
            machines,
            left_out: BTreeSet::new(),
            run: None,
            confirming: None,
            details: BTreeSet::new(),
            timer: Task::ready(()),
            holds: Box::new(|_| None),
            work: Box::new(|_| None),
            _subscriptions: subscriptions,
        }
    }

    /// Has the countdown to rho-ui's restart wait while `holds` names what
    /// it would cut short. `work` says that of the desktop app, for
    /// [`Self::hold`].
    pub(crate) fn wait_while(
        &mut self,
        holds: impl Fn(&mut App) -> Option<Hold> + 'static,
        work: impl Fn(&App) -> Option<Hold> + 'static,
    ) {
        self.holds = Box::new(holds);
        self.work = Box::new(work);
    }

    /// rho-ui's own update, then each machine's Rho that has one, or had
    /// one in the last run, or doesn't connect for its version, or connects
    /// but is older than rho-ui needs, or whose check for a newer one
    /// failed; machines that can't be reached come last, when there is
    /// anything else.
    pub(crate) fn rows(&self, cx: &App) -> Vec<Row> {
        let machines = self.machines.read(cx);
        let installs = self.installs.read(cx);
        let mut rows: Vec<Row> = self.app_row(cx).into_iter().collect();
        // rho-ui installed its update in this run, so its restart connects
        // to a Rho updated with it.
        let app_installed = self.run.as_ref().is_some_and(|run| run.app)
            && self
                .app_update
                .read(cx)
                .offer()
                .is_some_and(|offer| offer.state == OfferState::Installed);
        let running = self.run.as_ref().map(|run| run.stage) == Some(Stage::Running);
        for machine in machines.iter() {
            let id = &machine.id;
            let ran = self.run.as_ref().and_then(|run| run.rho.get(id));
            let (mut from, mut to) = ran.cloned().unwrap_or_else(|| {
                let installed = installs
                    .installed(id)
                    .map(|version| version.to_owned().into());
                (installed, None)
            });
            let offer = installs.offer(id, cx);
            let status = machines.status(id);
            let state = match (offer, status) {
                (Some(Offer::Changing(Change::Update)), _) => RowState::Installing,
                (
                    Some(Offer::Failed {
                        change: Change::Update,
                        why,
                    }),
                    _,
                ) => RowState::Failed { why, command: None },
                (_, Some(MachineStatus::NotBack(why))) => RowState::NotBack { why: why.clone() },
                (_, Some(MachineStatus::OlderDaemon { .. } | MachineStatus::OlderRho)) => {
                    self.older(id, cx)
                }
                // Updated with rho-ui, whose own restart connects them.
                (_, Some(MachineStatus::NewerDaemon)) if app_installed && ran.is_some() => {
                    RowState::Done
                }
                (_, Some(MachineStatus::NewerDaemon)) => RowState::Newer,
                (
                    Some(Offer::Restart {
                        version,
                        waiting_for,
                    }),
                    status,
                ) => {
                    if let Some(MachineStatus::Ready { version, .. }) = status {
                        from = Some(version.clone());
                    }
                    to = Some(version);
                    match waiting_for {
                        0 => RowState::Restarting,
                        tasks => RowState::Waits { tasks },
                    }
                }
                (Some(Offer::Update { latest }), _) => {
                    to = Some(latest);
                    RowState::Available
                }
                (Some(Offer::InTerminal { latest, command }), _) => {
                    to = Some(latest);
                    RowState::InTerminal { command }
                }
                (_, Some(MachineStatus::Connecting)) if running && ran.is_some() => {
                    RowState::Restarting
                }
                (
                    _,
                    Some(MachineStatus::Ready {
                        version,
                        fit: Fit::Older,
                        ..
                    }),
                ) if !self.settling(id, cx) => {
                    rows.extend(self.behind(id, version, cx));
                    continue;
                }
                // Also of a machine an earlier run updated.
                (_, Some(MachineStatus::Ready { version, .. }))
                    if installs.check_failure(id).is_some() && !self.settling(id, cx) =>
                {
                    (from, to) = (Some(version.clone()), None);
                    RowState::CheckFailed
                }
                (_, Some(MachineStatus::Ready { .. })) if ran.is_some() => RowState::Done,
                (_, Some(MachineStatus::Offline(_) | MachineStatus::Failed(_))) => {
                    RowState::Unreachable
                }
                _ => continue,
            };
            rows.push(Row {
                item: Item::Rho(id.clone()),
                from,
                to,
                state,
            });
        }
        rows.sort_by_key(|row| row.state == RowState::Unreachable);
        if (rows.first()).is_some_and(|row| row.state == RowState::Unreachable) {
            rows.clear();
        }
        rows
    }

    /// Whether a check for a newer Rho failed on a connected machine, which
    /// no other row says.
    fn check_failed(&self, cx: &App) -> bool {
        let rows = self.rows(cx);
        rows.iter().any(|row| row.state == RowState::CheckFailed)
    }

    /// What `machine`'s row says while its daemon doesn't connect for being
    /// older than rho-ui.
    fn older(&self, machine: &MachineId, cx: &App) -> RowState {
        let installs = self.installs.read(cx);
        // An older daemon over a bridge updates rho itself.
        let update_out = matches!(installs.offer(machine, cx), Some(Offer::Update { .. }))
            || installs.offers_daemon_update(machine, cx);
        let fix = if update_out {
            OlderFix::Update
        } else if self.machines.read(cx).restarts_older(machine) {
            OlderFix::Restart
        } else {
            OlderFix::ByHand
        };
        RowState::Older { fix }
    }

    /// Whether `machine`'s Rho is in a run under way, or one that ended just
    /// now: it may yet restart into its update, though the old one still runs.
    fn settling(&self, machine: &MachineId, cx: &App) -> bool {
        let now = cx.background_executor().now();
        self.run.as_ref().is_some_and(|run| {
            run.rho.contains_key(machine)
                && match run.stage {
                    Stage::Done(until) => now < until,
                    _ => run.open(),
                }
        })
    }

    /// The row of `machine`'s Rho `running`, older than rho-ui needs, for
    /// which no update is offered ([`RowState::Behind`]). `None` while the
    /// first check of it is under way, or once one found that the newest out
    /// there isn't new enough either: then nothing can be done about it.
    fn behind(&self, machine: &MachineId, running: &SharedString, cx: &App) -> Option<Row> {
        let installs = self.installs.read(cx);
        let installed = installs
            .restart_runs(machine, running)
            .filter(|installed| fit::is_enough(installed))
            .map(|installed| SharedString::from(installed.to_owned()));
        let stuck = installed.is_none() && installs.newest(machine).is_some();
        (!stuck && !installs.checking_first(machine)).then(|| Row {
            item: Item::Rho(machine.clone()),
            from: Some(running.clone()),
            to: installed.clone(),
            state: RowState::Behind { installed },
        })
    }

    /// What updates Rho on `machine`: the dialog where its row offers an
    /// update or follows one, another check where the last one failed, its
    /// daemon where that updates Rho but can't tell whether a newer one is
    /// out, else a command there.
    fn remedy(&self, machine: &MachineId, cx: &App) -> Remedy {
        let rows = self.rows(cx).into_iter();
        let mut of_machine = rows.filter(|row| row.item == Item::Rho(machine.clone()));
        match of_machine.next().map(|row| row.state) {
            Some(
                RowState::Available
                | RowState::Installing
                | RowState::Restarting
                | RowState::Installed
                | RowState::Waits { .. }
                | RowState::Failed { .. }
                | RowState::NotBack { .. }
                | RowState::Older {
                    fix: OlderFix::Update | OlderFix::Restart,
                }
                | RowState::Behind { installed: Some(_) },
            ) => Remedy::Dialog,
            Some(RowState::Done | RowState::Newer) => Remedy::Nothing,
            Some(
                RowState::InTerminal { .. }
                | RowState::Older {
                    fix: OlderFix::ByHand,
                }
                | RowState::Behind { installed: None }
                | RowState::CheckFailed
                | RowState::Unreachable,
            )
            | None => {
                let installs = self.installs.read(cx);
                let newest = installs.newest(machine);
                let reached = !matches!(
                    self.machines.read(cx).status(machine),
                    Some(MachineStatus::Offline(_) | MachineStatus::Failed(_))
                );
                let failure = installs.check_failure(machine).filter(|_| reached);
                let has_newest = newest.is_some() && newest == installs.installed(machine);
                match installs.offer(machine, cx) {
                    Some(Offer::InTerminal { command, .. }) => Remedy::ByHand(command),
                    _ if let Some(why) = failure => Remedy::Check(why.to_owned().into()),
                    _ if has_newest || installs.checking(machine) => Remedy::Nothing,
                    _ if installs.offers_daemon_update(machine, cx) => Remedy::Daemon,
                    _ => Remedy::ByHand("rho update".into()),
                }
            }
        }
    }

    /// rho-ui's own row, while a newer rho-ui is out.
    fn app_row(&self, cx: &App) -> Option<Row> {
        let update = self.app_update.read(cx);
        let offer = update.offer()?;
        let restart = update.server().map_or(Restart::Idle, Server::restart);
        let state = match (&offer.state, restart) {
            (OfferState::Available, _) => RowState::Available,
            (OfferState::Installing, _) => RowState::Installing,
            (OfferState::Installed, Restart::Idle) => RowState::Installed,
            (OfferState::Installed, Restart::Running) => RowState::Restarting,
            (OfferState::Installed, Restart::Waiting(tasks)) => RowState::Waits { tasks },
            (OfferState::Installed, Restart::NotBack) => RowState::NotBack {
                why: not_back(&self.machines.read(cx).label(&MachineId::local())).into(),
            },
            (OfferState::Failed { why, command }, _) => RowState::Failed {
                why: why.clone().into(),
                command: command.clone().map(Into::into),
            },
        };
        Some(Row {
            item: Item::App,
            from: Some(env!("CARGO_PKG_VERSION").into()),
            to: Some(offer.latest.clone().into()),
            state,
        })
    }

    /// rho-ui's update on offer and the Rho it needs, if it says which.
    pub(crate) fn together(&self, rows: &[Row], cx: &App) -> Option<Together> {
        let offer = self.app_update.read(cx).offer()?;
        let needs = offer.needs_rho.clone()?;
        // A version that doesn't parse is never taken for an older one.
        let below = |version: &str| {
            semver::Version::parse(version)
                .ok()
                .filter(|version| *version < needs)
        };
        let app_runs = self.run.as_ref().is_some_and(|run| run.app && run.open());
        let rho = rows
            .iter()
            .filter_map(|row| {
                let Item::Rho(machine) = &row.item else {
                    return None;
                };
                let with_app =
                    row.state == RowState::Available || (app_runs && self.ran(&row.item));
                with_app.then_some(())?;
                Some((machine.clone(), below(row.from.as_deref()?)?))
            })
            .collect();
        let installs = self.installs.read(cx);
        let short = self
            .machines
            .read(cx)
            .iter()
            .map(|machine| machine.id.clone())
            .filter(|id| installs.newest(id).and_then(below).is_some())
            .collect();
        Some(Together {
            app: offer.latest.clone().into(),
            needs,
            rho,
            short,
        })
    }

    /// Where the updates in `rows` are: counting down to rho-ui's restart,
    /// then anything installing or restarting, then anything out to
    /// install. The footer's entry and the dialog both follow it.
    pub(crate) fn phase(&self, rows: &[Row], cx: &App) -> Phase {
        if let Some(seconds) = self.seconds_left(cx) {
            Phase::Countdown(seconds)
        } else if let Some(Stage::Held(hold)) = self.run.as_ref().map(|run| run.stage) {
            Phase::Held(hold)
        } else if rows.iter().any(|row| row.state.busy()) {
            let mut busy = rows.iter().filter(|row| row.state.busy());
            if busy.all(|row| row.item == Item::App && row.state == RowState::Restarting) {
                Phase::Restarting
            } else {
                Phase::Running
            }
        } else if rows.iter().any(|row| row.state == RowState::Available) {
            Phase::Choosing
        } else {
            Phase::Settled
        }
    }

    /// What the next run would update, of `rows`.
    pub(crate) fn chosen(&self, rows: &[Row]) -> Chosen {
        let chosen = || {
            rows.iter()
                .filter(|row| row.state == RowState::Available && !self.left_out(&row.item))
        };
        Chosen {
            count: chosen().count(),
            app: chosen().any(|row| row.item == Item::App),
            rho: chosen().any(|row| matches!(row.item, Item::Rho(_))),
        }
    }

    /// What the footer's entry says, if anything: the countdown to rho-ui's
    /// restart, then the run under way, then what needs the user, then a
    /// restart of rho-ui put off, updates out, Rho older than rho-ui needs,
    /// Rho waiting for its tasks,
    /// and for a moment after a run, that it ended.
    pub(crate) fn entry(&self, cx: &App) -> Option<Entry> {
        let rows = self.rows(cx);
        match self.phase(&rows, cx) {
            Phase::Countdown(seconds) => return Some(Entry::Restarting { seconds }),
            Phase::Held(hold) => return Some(Entry::Held(hold)),
            Phase::Restarting => return Some(Entry::RestartingNow),
            Phase::Running => {
                let busy = rows.iter().filter(|row| row.state.busy());
                let ran: Vec<&Row> = rows.iter().filter(|row| self.ran(&row.item)).collect();
                let (done, of) = if ran.iter().any(|row| row.state.busy()) {
                    let done = ran.iter().filter(|row| !row.state.busy()).count();
                    (done, ran.len())
                } else {
                    (0, busy.clone().count())
                };
                let on = busy.map(|row| self.short_name(&row.item, cx)).next();
                return Some(Entry::Updating {
                    at: done + 1,
                    of,
                    on: on.unwrap_or_default(),
                });
            }
            Phase::Choosing | Phase::Settled => {}
        }
        let needs: Vec<&Row> = rows.iter().filter(|row| row.state.needs_you()).collect();
        if let Some(first) = needs.first() {
            return Some(Entry::NeedYou {
                count: needs.len(),
                machines: needs.iter().all(|row| matches!(row.item, Item::Rho(_))),
                one: self.name(&first.item, cx),
            });
        }
        if rows.iter().any(|row| row.state == RowState::Installed) {
            return Some(Entry::RestartToFinish);
        }
        let available = rows
            .iter()
            .filter(|row| matches!(row.state, RowState::Available | RowState::InTerminal { .. }))
            .count();
        if available > 0 {
            return Some(Entry::Available { count: available });
        }
        let behind: Vec<(&Row, bool)> = rows
            .iter()
            .filter_map(|row| match &row.state {
                RowState::Behind { installed } => Some((row, installed.is_some())),
                _ => None,
            })
            .collect();
        if let Some((first, restart)) = behind.first() {
            return Some(Entry::Behind {
                count: behind.len(),
                one: self.name(&first.item, cx),
                restart: *restart,
            });
        }
        let waiting: Vec<(&Row, u64)> = rows
            .iter()
            .filter_map(|row| match row.state {
                RowState::Waits { tasks } => Some((row, tasks)),
                _ => None,
            })
            .collect();
        if let Some((first, tasks)) = waiting.first() {
            return Some(Entry::Waiting {
                count: waiting.len(),
                one: self.name(&first.item, cx),
                tasks: *tasks,
            });
        }
        let now = cx.background_executor().now();
        match self.run.as_ref().map(|run| run.stage) {
            Some(Stage::Done(until)) if now < until && !self.check_failed(cx) => {
                Some(Entry::UpToDate)
            }
            _ => None,
        }
    }

    /// rho-ui's own update, for UI tests.
    #[cfg(test)]
    pub(crate) fn app_update(&self) -> &Entity<AppUpdate> {
        &self.app_update
    }

    /// `item`'s name in a row: "Rho UI", or "Rho on {machine}".
    pub(crate) fn name(&self, item: &Item, cx: &App) -> SharedString {
        match item {
            Item::App => "Rho UI".into(),
            Item::Rho(machine) => {
                format!("Rho on {}", self.machines.read(cx).label(machine)).into()
            }
        }
    }

    /// `item` in a word: "Rho UI", or the machine's label.
    fn short_name(&self, item: &Item, cx: &App) -> SharedString {
        match item {
            Item::App => "Rho UI".into(),
            Item::Rho(machine) => self.machines.read(cx).label(machine),
        }
    }

    /// The whole seconds left before rho-ui restarts, while it counts down.
    pub(crate) fn seconds_left(&self, cx: &App) -> Option<u64> {
        let Some(Stage::Countdown(at)) = self.run.as_ref().map(|run| run.stage) else {
            return None;
        };
        let left = at.saturating_duration_since(cx.background_executor().now());
        Some(left.as_secs() + u64::from(left.subsec_nanos() > 0))
    }

    /// Whether the next run leaves `item` out.
    pub(crate) fn left_out(&self, item: &Item) -> bool {
        self.left_out.contains(item)
    }

    /// Whether the last run included `item`.
    pub(crate) fn ran(&self, item: &Item) -> bool {
        self.run.as_ref().is_some_and(|run| run.includes(item))
    }

    /// Whether `item`'s failure shows what was said.
    pub(crate) fn shows_details(&self, item: &Item) -> bool {
        self.details.contains(item)
    }

    /// The row whose Restart now asks first, if one does.
    pub(crate) fn confirming(&self) -> Option<&Item> {
        self.confirming.as_ref()
    }

    /// What restarting rho-ui, or the server of this page, would cut short
    /// now, which Restart rho-ui asks nothing about.
    pub(crate) fn hold(&self, cx: &App) -> Option<Hold> {
        match self.app_update.read(cx).server() {
            Some(server) => server.hold(),
            None => (self.work)(cx),
        }
    }

    /// What to say while no update is out: that there is nothing to update
    /// only once rho-ui's check ended and none of Rho's failed.
    pub(crate) fn none_out(&self, cx: &App) -> &'static str {
        let check = if self.check_failed(cx) {
            Check::Failed
        } else {
            self.app_update.read(cx).check()
        };
        match check {
            Check::Done => "Nothing to update",
            Check::Pending => "Checking for updates…",
            Check::Failed => "Couldn't check for updates",
            Check::Never => "This Rho UI doesn't update itself",
        }
    }

    /// Whether restarting the server of this page ends a terminal.
    pub(crate) fn ends_terminals(&self, cx: &App) -> bool {
        let update = self.app_update.read(cx);
        update.server().is_some_and(Server::ends_terminals)
    }

    /// Leaves `item` out of the next run, or puts it back.
    pub(crate) fn toggle(&mut self, item: &Item, cx: &mut Context<'_, Self>) {
        if !self.left_out.remove(item) {
            self.left_out.insert(item.clone());
        }
        cx.notify();
    }

    /// Puts `item` back in the next run, if it was left out.
    fn include(&mut self, item: &Item, cx: &mut Context<'_, Self>) {
        if self.left_out.remove(item) {
            cx.notify();
        }
    }

    /// Shows or hides what `item`'s failure said.
    pub(crate) fn toggle_details(&mut self, item: &Item, cx: &mut Context<'_, Self>) {
        if !self.details.remove(item) {
            self.details.insert(item.clone());
        }
        cx.notify();
    }

    /// Has `item`'s Restart now ask first, in its row, or stop asking.
    pub(crate) fn confirm_restart(&mut self, item: Option<Item>, cx: &mut Context<'_, Self>) {
        self.confirming = item;
        cx.notify();
    }

    /// Updates every row that has an update out and wasn't left out, as one
    /// run.
    pub(crate) fn update(&mut self, cx: &mut Context<'_, Self>) {
        let chosen: Vec<Row> = self
            .rows(cx)
            .into_iter()
            .filter(|row| row.state == RowState::Available && !self.left_out(&row.item))
            .collect();
        self.run = Some(Run::new());
        for row in chosen {
            self.start(row, cx);
        }
    }

    /// Updates `item` alone, as after a failure: in the run under way, if
    /// one is, else as a run of its own.
    pub(crate) fn update_one(&mut self, item: &Item, cx: &mut Context<'_, Self>) {
        if let Some(row) = self.rows(cx).into_iter().find(|row| row.item == *item) {
            self.details.remove(item);
            if !self.run.as_ref().is_some_and(Run::open) {
                self.run = Some(Run::new());
            }
            self.start(row, cx);
        }
    }

    /// Installs `row`'s update in the run, which runs again: a countdown
    /// stops until this install ends too.
    fn start(&mut self, row: Row, cx: &mut Context<'_, Self>) {
        let run = self.run.get_or_insert_with(Run::new);
        run.stage = Stage::Running;
        self.timer = Task::ready(());
        match &row.item {
            Item::App => {
                run.app = true;
                self.app_update.update(cx, AppUpdate::install);
            }
            Item::Rho(machine) => {
                run.rho.insert(machine.clone(), (row.from, row.to));
                self.installs
                    .update(cx, |installs, cx| installs.update(machine, cx));
            }
        }
        cx.notify();
    }

    /// Restarts rho-ui into its update now. Should that fail, the footer
    /// offers it again.
    pub(crate) fn restart_app(&mut self, cx: &mut Context<'_, Self>) {
        self.put_off(cx);
        self.app_update.update(cx, AppUpdate::restart);
    }

    /// Stops the countdown, or its wait: rho-ui restarts when the user asks.
    pub(crate) fn not_now(&mut self, cx: &mut Context<'_, Self>) {
        self.put_off(cx);
    }

    fn put_off(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(run) = &mut self.run {
            run.stage = Stage::PutOff;
        }
        self.timer = Task::ready(());
        cx.notify();
    }

    /// Something changed. What a row shows and asks follows its state. A
    /// run whose every install ended, with nothing of it needing the user,
    /// counts down to rho-ui's restart if it updated rho-ui, else the
    /// footer says it ended, for a moment. Something of it needing the
    /// user holds it, or stops its countdown, until that is fixed.
    fn advance(&mut self, cx: &mut Context<'_, Self>) {
        cx.notify();
        let rows = self.rows(cx);
        let needs = |item: &Item| {
            rows.iter()
                .any(|row| row.item == *item && row.state.needs_you())
        };
        self.details.retain(|item| needs(item));
        self.confirming.take_if(|item| {
            let waits = |row: &Row| matches!(row.state, RowState::Waits { .. });
            !rows.iter().any(|row| row.item == *item && waits(row))
        });
        let in_page = self.app_update.read(cx).server().is_some();
        let Some(run) = &mut self.run else {
            return;
        };
        let app = rows.iter().find(|row| row.item == Item::App);
        let fell_through = app
            .is_some_and(|row| matches!(row.state, RowState::Available | RowState::Failed { .. }));
        // Its install failed, or the ask for it got lost. Another page may
        // install it then, and says when to restart.
        if in_page && fell_through && run.app && matches!(run.stage, Stage::Running) {
            run.app = false;
            if run.rho.is_empty() {
                run.stage = Stage::PutOff;
            }
        }
        let ran: Vec<&Row> = rows.iter().filter(|row| run.includes(&row.item)).collect();
        let held = ran.iter().any(|row| row.state.needs_you());
        let installed = app.is_some_and(|row| row.state == RowState::Installed);
        match run.stage {
            // Another page had the server restart.
            Stage::Countdown(_) | Stage::Held(_) if !held && !installed => {
                run.stage = Stage::PutOff;
                self.timer = Task::ready(());
                return;
            }
            Stage::Countdown(_) | Stage::Held(_) if held => {
                run.stage = Stage::Running;
                self.timer = Task::ready(());
                return;
            }
            Stage::Running => {}
            Stage::Countdown(_) | Stage::Held(_) | Stage::PutOff | Stage::Done(_) => return,
        }
        let installs = self.installs.read(cx);
        let installing = |row: &&Row| match &row.item {
            _ if !run.app => row.state.busy(),
            Item::App => row.state == RowState::Installing,
            Item::Rho(machine) => installs.is_changing(machine),
        };
        if held || (run.app && !installed) || ran.iter().any(installing) {
            return;
        }
        if run.app {
            self.count_down(cx);
            self.timer = cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(TICK).await;
                if !this.update(cx, Self::count_down).unwrap_or(false) {
                    break;
                }
            });
        } else {
            run.stage = Stage::Done(cx.background_executor().now() + DONE_SHOWN);
            self.timer = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DONE_SHOWN).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            });
        }
    }

    /// Moves the countdown to rho-ui's restart on: starts it, restarts once
    /// it ends, or while something holds it, waits, to count afresh after.
    /// Says whether there is more to wait for.
    fn count_down(&mut self, cx: &mut Context<'_, Self>) -> bool {
        let now = cx.background_executor().now();
        let hold = (self.holds)(cx);
        let Some(run) = &mut self.run else {
            return false;
        };
        let next = match (run.stage, hold) {
            (Stage::PutOff | Stage::Done(_), _) => return false,
            (Stage::Running | Stage::Countdown(_) | Stage::Held(_), Some(hold)) => {
                Stage::Held(hold)
            }
            (Stage::Countdown(at), None) if now >= at => {
                self.restart_app(cx);
                return false;
            }
            (Stage::Countdown(at), None) => Stage::Countdown(at),
            (Stage::Running | Stage::Held(_), None) => Stage::Countdown(now + RESTART_COUNTDOWN),
        };
        // A countdown shows another number each time.
        if run.stage != next || matches!(next, Stage::Countdown(_)) {
            run.stage = next;
            cx.notify();
        }
        true
    }
}
