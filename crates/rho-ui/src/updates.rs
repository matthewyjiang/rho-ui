//! Updates: rho-ui's own and each machine's Rho, in one list
//! ([`Updates::rows`]), summed up in the one entry the sidebar's footer
//! shows for them ([`Updates::entry`]) and listed in the Updates dialog
//! ([`dialog`]), opened from that entry and from Settings → About.
//!
//! Update installs what the user left checked as one run: rho-ui's own
//! update and `rho update` on each machine, together. Each Rho restarts
//! into its update by itself once nothing would be cut short, and rho-ui
//! connects again ([`crate::app`]). rho-ui restarts into its own last, once
//! every install ended, after a countdown the user can stop.

mod dialog;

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
    ParentElement as _, SharedString, Styled as _, Subscription, Task,
};
use web_time::Instant;

use crate::{
    app_update::{AppOffer, AppUpdate},
    machines::{MachineId, MachineStatus, Machines},
    rho_install::{Change, Installs, Offer},
};

pub(crate) use dialog::open;

/// How long rho-ui counts down before it restarts into its own update, so
/// the restart never comes as a surprise: the length the user chose on the
/// mockup of this flow.
pub(crate) const RESTART_COUNTDOWN: Duration = Duration::from_secs(5);

/// How long the footer says "Up to date" after a run: as long as GPUI Kit
/// shows a notification (`gpui-component` 0.11.0, `notification.rs:885`).
const DONE_SHOWN: Duration = Duration::from_secs(5);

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
    /// Rho: installed, and its daemon restarting into it.
    Restarting,
    /// rho-ui: installed, waiting to restart into it.
    Installed,
    /// Rho: installed, and its daemon restarts into it once `tasks` end.
    Waits { tasks: u64 },
    /// Updated in the last run.
    Done,
    /// The update failed; why, in the script's or rho's words.
    Failed { why: SharedString },
    /// Rho: its daemon didn't come back from a restart; why.
    NotBack { why: SharedString },
    /// Rho: its daemon is older than rho-ui, so it doesn't connect, until
    /// `fix`.
    Older { fix: OlderFix },
    /// Rho: its daemon is newer than rho-ui, so it doesn't connect.
    Newer,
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
            Self::Restarting { seconds } => format!("Restarting rho-ui in {seconds} s"),
            Self::Updating { at, of, .. } => format!("Updating · {at} of {of}"),
            Self::NeedYou { count: 1, one, .. } => format!("{one} needs you"),
            Self::NeedYou {
                count,
                machines: true,
                ..
            } => format!("{count} machines need you"),
            Self::NeedYou { count, .. } => format!("{count} updates need you"),
            Self::RestartToFinish => "Restart rho-ui to finish".to_owned(),
            Self::Available { .. } => "Updates available".to_owned(),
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
            Self::Waiting { count, .. } => format!("{count} machines update after their tasks"),
            Self::UpToDate => "Up to date".to_owned(),
        }
    }

    /// Its icon.
    pub(crate) fn icon(&self) -> Lucide {
        match self {
            Self::Restarting { .. } | Self::Updating { .. } => Lucide::LoaderCircle,
            Self::NeedYou { .. } => Lucide::TriangleAlert,
            Self::RestartToFinish => Lucide::RotateCw,
            Self::Available { .. } => Lucide::CircleArrowUp,
            Self::Waiting { .. } => Lucide::Clock,
            Self::UpToDate => Lucide::CircleCheck,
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
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let color = match entry {
        Entry::NeedYou { .. } => theme.warning,
        Entry::UpToDate => theme.success,
        _ => theme.foreground,
    };
    let icon = match entry {
        Entry::Restarting { .. } | Entry::Updating { .. } => {
            Spinner::new().xsmall().into_any_element()
        }
        _ => Icon::new(entry.icon()).xsmall().into_any_element(),
    };
    let end = match entry {
        Entry::Available { count } => Some(
            Tag::secondary()
                .xsmall()
                .rounded_full()
                .child(count.to_string())
                .into_any_element(),
        ),
        Entry::Updating { on, .. } => Some(
            div()
                .text_color(theme.muted_foreground)
                .child(on.clone())
                .into_any_element(),
        ),
        _ => None,
    };
    let (updates, machines) = (updates.clone(), machines.clone());
    Button::new("updates-entry")
        .ghost()
        .small()
        .w_full()
        .justify_start()
        .accessibility_label(entry.text())
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .text_xs()
                .text_color(color)
                .child(icon)
                .child(div().flex_1().min_w_0().truncate().child(entry.text()))
                .children(end),
        )
        .on_click(move |_, window, cx| open(&updates, &machines, window, cx))
        .into_any_element()
}

/// What a run updates: rho-ui if `app`, and the Rho on each machine of
/// `rho`, from the version it ran to the one it updates to.
#[derive(Debug, Default)]
struct Run {
    app: bool,
    rho: BTreeMap<MachineId, (Option<SharedString>, Option<SharedString>)>,
    /// Every install ended, and what follows was done.
    ended: bool,
}

impl Run {
    fn includes(&self, item: &Item) -> bool {
        match item {
            Item::App => self.app,
            Item::Rho(machine) => self.rho.contains_key(machine),
        }
    }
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
    /// The machine whose Restart now asks first, in its row.
    confirming: Option<MachineId>,
    /// The rows whose failure shows what was said.
    details: BTreeSet<Item>,
    /// When rho-ui restarts into its update, counting down to it.
    restart_at: Option<Instant>,
    /// Counts down to `restart_at`, or to the end of "Up to date".
    timer: Task<()>,
    /// When the footer stops saying "Up to date".
    done_until: Option<Instant>,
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
            restart_at: None,
            timer: Task::ready(()),
            done_until: None,
            _subscriptions: subscriptions,
        }
    }
    /// rho-ui's own update, then each machine's Rho that has one, or had
    /// one in the last run, or doesn't connect for its version; machines
    /// that can't be reached come last, when there is anything else.
    pub(crate) fn rows(&self, cx: &App) -> Vec<Row> {
        let machines = self.machines.read(cx);
        let installs = self.installs.read(cx);
        let mut rows: Vec<Row> = self.app_row(cx).into_iter().collect();
        let mut unreachable = Vec::new();
        for machine in machines.iter() {
            let id = &machine.id;
            let ran = self.run.as_ref().and_then(|run| run.rho.get(id));
            let (mut from, mut to) = ran.cloned().unwrap_or_else(|| {
                let installed = installs
                    .installed(id)
                    .map(|version| version.to_owned().into());
                (installed, None)
            });
            let app_ran = self.run.as_ref().is_some_and(|run| run.app);
            let offer = installs.offer(id, cx);
            let status = machines.status(id);
            let update_out = matches!(offer, Some(Offer::Update { .. }));
            let older = |restarts: bool| {
                let fix = if update_out {
                    OlderFix::Update
                } else if restarts {
                    OlderFix::Restart
                } else {
                    OlderFix::ByHand
                };
                RowState::Older { fix }
            };
            let state = match (offer, status) {
                (Some(Offer::Changing(Change::Update)), _) => RowState::Installing,
                (
                    Some(Offer::Failed {
                        change: Change::Update,
                        why,
                    }),
                    _,
                ) => RowState::Failed { why },
                (_, Some(MachineStatus::NotBack(why))) => RowState::NotBack { why: why.clone() },
                (_, Some(MachineStatus::OlderDaemon { .. })) => older(machines.restarts_older(id)),
                (_, Some(MachineStatus::OlderRho)) => older(false),
                // Updated with rho-ui, whose own restart connects them.
                (_, Some(MachineStatus::NewerDaemon)) if app_ran && ran.is_some() => RowState::Done,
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
                (_, Some(MachineStatus::Connecting)) if ran.is_some() => RowState::Restarting,
                (_, Some(MachineStatus::Ready { .. })) if ran.is_some() => RowState::Done,
                (_, Some(MachineStatus::Failed(_))) => {
                    unreachable.push(Row {
                        item: Item::Rho(id.clone()),
                        from,
                        to,
                        state: RowState::Unreachable,
                    });
                    continue;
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
        if !rows.is_empty() {
            rows.extend(unreachable);
        }
        rows
    }

    /// rho-ui's own row, while a newer rho-ui is out.
    fn app_row(&self, cx: &App) -> Option<Row> {
        let offer = self.app_update.read(cx).offer()?;
        let state = match offer {
            AppOffer::Available { .. } => RowState::Available,
            AppOffer::Installing { .. } => RowState::Installing,
            AppOffer::Installed { .. } => RowState::Installed,
            AppOffer::Failed { why, .. } => RowState::Failed { why: why.clone() },
        };
        Some(Row {
            item: Item::App,
            from: Some(env!("CARGO_PKG_VERSION").into()),
            to: Some(offer.latest().clone()),
            state,
        })
    }

    /// What the footer's entry says, if anything: the countdown to rho-ui's
    /// restart, then the run under way, then what needs the user, then a
    /// restart of rho-ui put off, updates out, Rho waiting for its tasks,
    /// and for a moment after a run, that it ended.
    pub(crate) fn entry(&self, cx: &App) -> Option<Entry> {
        if let Some(seconds) = self.seconds_left(cx) {
            return Some(Entry::Restarting { seconds });
        }
        let rows = self.rows(cx);
        let ran: Vec<&Row> = rows
            .iter()
            .filter(|row| self.run.as_ref().is_some_and(|run| run.includes(&row.item)))
            .collect();
        let busy: Vec<&Row> = rows.iter().filter(|row| row.state.busy()).collect();
        if let Some(first) = busy.first() {
            let in_run = ran.iter().any(|row| row.state.busy());
            let (done, of) = if in_run {
                let done = ran.iter().filter(|row| !row.state.busy()).count();
                (done, ran.len())
            } else {
                (0, busy.len())
            };
            return Some(Entry::Updating {
                at: done + 1,
                of,
                on: self.short_name(&first.item, cx),
            });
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
        self.done_until
            .is_some_and(|until| now < until)
            .then_some(Entry::UpToDate)
    }

    /// rho-ui's own update, for UI tests.
    #[cfg(test)]
    pub(crate) fn app_update(&self) -> &Entity<AppUpdate> {
        &self.app_update
    }

    /// `item`'s name in a row: "rho-ui", or "Rho on {machine}".
    pub(crate) fn name(&self, item: &Item, cx: &App) -> SharedString {
        match item {
            Item::App => "rho-ui".into(),
            Item::Rho(machine) => {
                format!("Rho on {}", self.machines.read(cx).label(machine)).into()
            }
        }
    }

    /// `item` in a word: "rho-ui", or the machine's label.
    fn short_name(&self, item: &Item, cx: &App) -> SharedString {
        match item {
            Item::App => "rho-ui".into(),
            Item::Rho(machine) => self.machines.read(cx).label(machine),
        }
    }

    /// The whole seconds left before rho-ui restarts, while it counts down.
    pub(crate) fn seconds_left(&self, cx: &App) -> Option<u64> {
        let left = self
            .restart_at?
            .saturating_duration_since(cx.background_executor().now());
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

    /// The machine whose Restart now asks first, if one does.
    pub(crate) fn confirming(&self) -> Option<&MachineId> {
        self.confirming.as_ref()
    }

    /// Leaves `item` out of the next run, or puts it back.
    pub(crate) fn toggle(&mut self, item: &Item, cx: &mut Context<'_, Self>) {
        if !self.left_out.remove(item) {
            self.left_out.insert(item.clone());
        }
        cx.notify();
    }

    /// Shows or hides what `item`'s failure said.
    pub(crate) fn toggle_details(&mut self, item: &Item, cx: &mut Context<'_, Self>) {
        if !self.details.remove(item) {
            self.details.insert(item.clone());
        }
        cx.notify();
    }

    /// Has `machine`'s Restart now ask first, in its row, or stop asking.
    pub(crate) fn confirm_restart(
        &mut self,
        machine: Option<MachineId>,
        cx: &mut Context<'_, Self>,
    ) {
        self.confirming = machine;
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
        self.run = None;
        self.restart_at = None;
        self.done_until = None;
        for row in chosen {
            self.start(row, cx);
        }
    }

    /// Updates `item` alone, as after a failure, in the run under way if
    /// there is one.
    pub(crate) fn update_one(&mut self, item: &Item, cx: &mut Context<'_, Self>) {
        if let Some(row) = self.rows(cx).into_iter().find(|row| row.item == *item) {
            self.details.remove(item);
            self.start(row, cx);
        }
    }

    /// Installs `row`'s update, in the run.
    fn start(&mut self, row: Row, cx: &mut Context<'_, Self>) {
        let run = self.run.get_or_insert_default();
        run.ended = false;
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

    /// Restarts rho-ui into its update now.
    pub(crate) fn restart_app(&mut self, cx: &mut Context<'_, Self>) {
        self.restart_at = None;
        self.app_update.update(cx, AppUpdate::restart);
    }

    /// Stops the countdown: rho-ui restarts when the user asks.
    pub(crate) fn not_now(&mut self, cx: &mut Context<'_, Self>) {
        self.restart_at = None;
        self.timer = Task::ready(());
        cx.notify();
    }

    /// Something changed. Once every install of the run under way ended,
    /// with none failed, rho-ui counts down to its restart if the run
    /// updated it, else the footer says the run ended, for a moment.
    fn advance(&mut self, cx: &mut Context<'_, Self>) {
        cx.notify();
        let Some(run) = &self.run else {
            return;
        };
        if run.ended {
            return;
        }
        let rows = self.rows(cx);
        let ran: Vec<&Row> = rows.iter().filter(|row| run.includes(&row.item)).collect();
        let installing =
            |row: &&Row| row.state == RowState::Installing || (!run.app && row.state.busy());
        if ran.iter().any(installing) {
            return;
        }
        let failed = ran.iter().any(|row| row.state.needs_you());
        let app = run.app;
        if let Some(run) = &mut self.run {
            run.ended = true;
        }
        if failed {
            return;
        }
        let now = cx.background_executor().now();
        if app {
            let restart_at = now + RESTART_COUNTDOWN;
            self.restart_at = Some(restart_at);
            self.timer = cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let restarted = this.update(cx, |this, cx| {
                    if this.restart_at != Some(restart_at) {
                        return true;
                    }
                    if cx.background_executor().now() >= restart_at {
                        this.restart_app(cx);
                        return true;
                    }
                    cx.notify();
                    false
                });
                if restarted.unwrap_or(true) {
                    break;
                }
            });
        } else {
            self.done_until = Some(now + DONE_SHOWN);
            self.timer = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DONE_SHOWN).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            });
        }
    }
}
