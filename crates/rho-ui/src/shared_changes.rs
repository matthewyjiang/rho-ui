//! Settings → Rho while machines keep settings the same: the settings of
//! All machines as one [`AgentSettings`], which the page draws as it draws
//! one machine's, and the changes a person makes there or on one machine
//! that syncs. [`SharedSetup`] says what each machine holds; this sends one
//! change to a group at a time, each against what the person saw when they made it, and
//! shows it meanwhile. One that didn't save leaves a [`Problem`] at its
//! setting, and the setting goes back to what it was. It lives with the app,
//! so closing Settings never cuts a change short.

use std::{collections::VecDeque, fmt, future::Future};

use futures::{
    future::{join_all, LocalBoxFuture},
    FutureExt as _,
};
use gpui_kit::{App, AppContext as _, Context, Entity, Global, SharedString, Subscription, Task};
use rho_ui_core::{
    agent_settings::{SettingChange, SettingKey, SettingSpec},
    shared_setup::{
        plain, use_on, Daemons, Effect, Held, Later, LaterChanges, Left, Machine, NewValue,
        Overview, Pending, Reach, Reading, Refusal, Row, Settled, Shared, SharedItem, SharedValue,
        Side, Standing, Trouble, Wanted,
    },
    sync::PERMISSION_MODE,
    AgentSettings, Daemon, DaemonError,
};

use crate::{
    machines::{MachineId, Machines},
    rho_settings::{ChangesLost, Loaded, Problem, Problems, RhoSettings, Tried},
    shared_setup::{pending_words, SharedSetup},
};

/// Whose settings a page shows and changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Those of every machine that syncs.
    All,
    /// One machine's own.
    One(MachineId),
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // No machine's ID has a space.
            Self::All => f.write_str("all machines"),
            Self::One(machine) => machine.fmt(f),
        }
    }
}

/// Whether machines keep setting `spec` the same, not each its own.
pub(crate) fn syncs(spec: &SettingSpec) -> bool {
    !spec.per_machine && !spec.read_only
}

/// The values a person picks one of to settle a setting.
pub(crate) struct Offers {
    pub(crate) values: Vec<Offer>,
    /// The machines that joined with a value of their own, which each may
    /// keep instead.
    pub(crate) unanswered: Vec<MachineId>,
    /// The machines that change to the one picked, each with what it has:
    /// only those named beside that, and those with the shared value. The
    /// others follow by themselves, ask for approval, or keep an override.
    pub(crate) on: Vec<(MachineId, SharedValue)>,
}

/// One of [`Offers`], and the names of the machines it is from.
pub(crate) struct Offer {
    pub(crate) value: SharedValue,
    pub(crate) from: Vec<String>,
}

/// What a person asked for.
#[derive(Clone, Debug)]
enum Ask {
    /// Another value, for all machines or as the one machine's override.
    Change(SettingChange),
    /// `value` for all machines, one of [`Offers`], and its `on`.
    Pick {
        value: SharedValue,
        on: Vec<(MachineId, SharedValue)>,
    },
    /// The shared value again, for the machines that don't have it yet, as
    /// this one.
    PassOn(MachineId),
    /// The shared value on `machine`, with what the person saw it allow.
    Follow {
        machine: MachineId,
        agreed: Vec<Effect>,
    },
    /// What each of these machines has now, as its override.
    Keep(Vec<MachineId>),
}

/// What a person is asked before a [`Work`] is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asks {
    Nothing,
    /// Whether to make what it changes on each machine.
    Changes,
    /// The same, knowing what Bypass allows, as it turns that on.
    Bypass,
}

/// One ask, on its way or waiting for the one before it.
pub(crate) struct Work {
    scope: Scope,
    /// The setting it was made at, which says how it went.
    key: SettingKey,
    /// Its group's leading setting.
    item: SettingKey,
    ask: Ask,
    /// The machines as the person saw them.
    seen: Overview,
    /// What the person was asked about, if they were.
    agreed: Option<Wanted>,
}

/// What came of a [`Work`].
#[derive(Default)]
struct Outcome {
    items: Vec<(MachineId, SharedItem)>,
    /// What wasn't saved and why, if anything wasn't.
    failed: Option<SharedString>,
    /// The machines that is about, if it is about some of them.
    by: Vec<MachineId>,
    /// Whether that is because the connection dropped.
    dropped: bool,
    /// The machines that refused. What they answered may hold a change that
    /// nobody here saw.
    refused: Vec<MachineId>,
}

/// Whether the value isn't on this machine: it refused, or only lacks what
/// one that didn't answer was to pass on.
fn lacks_it(settled: &Settled) -> bool {
    matches!(
        settled.left,
        Some(Left::Refused(_) | Left::Pending(Pending::NotThere))
    )
}

/// The machines of `settled` that refused.
fn refused(settled: &[Settled]) -> Vec<MachineId> {
    let refused = settled
        .iter()
        .filter(|settled| matches!(settled.left, Some(Left::Refused(_))));
    refused.map(|settled| settled.machine.clone()).collect()
}

/// A change for all machines that names what changes on each before it is
/// made: of a setting they keep separately, or one that turns on Bypass.
pub(crate) struct Question {
    pub(crate) label: String,
    /// The value for all machines.
    pub(crate) value: String,
    /// A line for each machine that changes, or keeps its own.
    pub(crate) changes: Vec<String>,
    /// What it changes on the machines that don't answer now, without the
    /// setting's name.
    pub(crate) later: Vec<LaterChanges>,
    /// Whether it turns on Bypass on a machine, which the person must read
    /// what that allows first.
    pub(crate) turns_on_bypass: bool,
    /// What is shared, if each machine that answers keeps its own.
    pub(crate) along: Option<Along>,
    work: Work,
}

/// What a change for all machines shares when every machine that answers
/// keeps its own.
pub(crate) struct Along {
    /// All that is shared, as in `Compact threshold 60%, target 40%`.
    pub(crate) what: String,
    /// What of it wasn't picked but is one machine's own, as in
    /// `From workstation: 60%`, as a group is only shared together.
    pub(crate) from: Option<String>,
    /// The machines that don't answer and may use it, as far as is known,
    /// by name.
    pub(crate) users: Vec<String>,
}

/// Why a first shared value isn't sent that no machine would use.
const EVERY_ONE_KEEPS: &str = "every machine has an override";
const CHANGES_NONE: &str = "it changes no machine now";

/// The settings that sync, and the changes made to them on their way.
pub(crate) struct SharedChanges {
    setup: Entity<SharedSetup>,
    rho_settings: Entity<RhoSettings>,
    overview: Overview,
    /// Only the machines that sync: what one that stopped last had says
    /// nothing of what the others share.
    synced: Overview,
    rows: Vec<Row>,
    /// The machines that sync, in Rho UI's order.
    syncing: Vec<MachineId>,
    /// Those that did until their connection dropped, and haven't said
    /// since: nothing tells yet that they stopped.
    returning: Vec<MachineId>,
    /// Those only another machine knows, by name.
    unlisted: Vec<String>,
    /// What each scope shows, changes on their way included.
    shown: Vec<(Scope, AgentSettings)>,
    waiting: VecDeque<Work>,
    /// At most one per group, as only changes to the same one build on each
    /// other.
    in_flight: Vec<(Work, Task<()>)>,
    problems: Problems<Scope>,
    question: Option<Question>,
    _subscriptions: [Subscription; 2],
}

/// The app's one, made when Settings first opens.
struct AppChanges(Entity<SharedChanges>);

impl Global for AppChanges {}

impl SharedChanges {
    /// The app's, over the app's [`SharedSetup`].
    pub(crate) fn shared(
        machines: &Entity<Machines>,
        rho_settings: &Entity<RhoSettings>,
        cx: &mut App,
    ) -> Entity<Self> {
        if let Some(AppChanges(changes)) = cx.try_global::<AppChanges>() {
            return changes.clone();
        }
        let setup = SharedSetup::shared(machines, rho_settings, cx);
        let changes = cx.new(|cx| {
            let mut this = Self {
                setup: setup.clone(),
                rho_settings: rho_settings.clone(),
                overview: Overview::default(),
                synced: Overview::default(),
                rows: Vec::new(),
                syncing: Vec::new(),
                returning: Vec::new(),
                unlisted: Vec::new(),
                shown: Vec::new(),
                waiting: VecDeque::new(),
                in_flight: Vec::new(),
                problems: Problems::default(),
                question: None,
                _subscriptions: [
                    cx.observe(&setup, |this: &mut Self, _, cx| this.refresh(cx)),
                    cx.observe(rho_settings, |this: &mut Self, _, cx| this.refresh(cx)),
                ],
            };
            this.refresh(cx);
            this
        });
        cx.set_global(AppChanges(changes.clone()));
        changes
    }

    /// Takes in what the machines say now.
    fn refresh(&mut self, cx: &mut Context<'_, Self>) {
        self.overview = self.setup.read(cx).overview(cx);
        let before = std::mem::take(&mut self.rows);
        let mut returning = std::mem::take(&mut self.returning);
        returning.append(&mut self.syncing);
        self.unlisted.clear();
        for known in self.overview.syncing() {
            match known.machine {
                Some(machine) => self.syncing.push(machine),
                None => self.unlisted.push(known.name),
            }
        }
        returning.retain(|id| {
            let is_silent =
                |machine: &Machine| matches!(machine.reach, Reach::Loading | Reach::Unreadable(_));
            !self.syncing.contains(id) && self.machine(id).is_some_and(is_silent)
        });
        self.returning = returning;
        self.synced = self.only_synced(&self.overview);
        self.rows = if self.syncing.is_empty() {
            Vec::new()
        } else {
            self.synced.rows()
        };
        // What an answer was given to is no longer what is on screen.
        let rows = &self.rows;
        self.problems.retain(|_, problem| match &problem.tried {
            Tried::Answer(machines) => {
                let (before, now) = (row_of(&before, &problem.key), row_of(rows, &problem.key));
                before.zip(now).is_some_and(|(a, b)| stays(a, b, machines))
            }
            _ => true,
        });
        let mut problems = std::mem::take(&mut self.problems);
        problems.retain(|scope, problem| *scope != Scope::All || !self.is_used_since(problem));
        self.problems = problems;
        self.show(cx);
        let settled = self.in_flight.is_empty() && self.waiting.is_empty();
        if settled {
            let shown = &self.shown;
            self.problems.retain(|scope, problem| {
                let settings = shown.iter().find(|(shown, _)| shown == scope);
                // A setting without a shared value has nothing to compare.
                let separate = *scope == Scope::All
                    && row_of(&self.rows, &problem.key)
                        .is_none_or(|row| !matches!(row.shared, Shared::Value(_)));
                separate || !settings.is_some_and(|(_, settings)| problem.is_moot(settings))
            });
        }
        cx.notify();
    }

    fn only_synced(&self, overview: &Overview) -> Overview {
        overview.only(|machine| self.syncing.contains(&machine.id))
    }

    /// Works out what each scope shows.
    fn show(&mut self, cx: &App) {
        self.shown.clear();
        let rho_settings = self.rho_settings.read(cx);
        let mut all: Option<AgentSettings> = None;
        for machine in &self.syncing {
            if !self.is_awake(machine) {
                continue;
            }
            let Some(Loaded::Ready(settings)) = rho_settings.loaded(machine) else {
                continue;
            };
            let mut own = settings.clone().in_plain_words();
            for held in self.rows.iter().filter_map(|row| held_on(row, machine)) {
                overlay(&mut own, held.local().into_iter().flatten());
            }
            let scope = Scope::One(machine.clone());
            overlay(&mut own, self.on_their_way(&scope));
            // The first machine describes the settings of all, and another
            // only those it lacks: none has a say in what the others'
            // settings are called. One whose `config.toml` can't be read now
            // has nothing to say of what they share.
            if !self.rows.is_empty() && self.trouble(machine).is_none() {
                match &mut all {
                    Some(all) => all.add_missing(settings),
                    None => all = Some(settings.clone().of_several()),
                }
            }
            self.shown.push((scope, own));
        }
        if let Some(mut all) = all {
            for row in &self.rows {
                if let Shared::Value(side) = &row.shared {
                    overlay(&mut all, &side.value);
                }
            }
            overlay(&mut all, self.on_their_way(&Scope::All));
            self.shown.push((Scope::All, all));
        }
    }

    fn works(&self) -> impl Iterator<Item = &Work> {
        let in_flight = self.in_flight.iter().map(|(work, _)| work);
        in_flight.chain(&self.waiting)
    }

    /// The values asked for in `scope` that aren't saved yet, oldest first.
    fn on_their_way<'a>(&'a self, scope: &'a Scope) -> impl Iterator<Item = &'a SettingChange> {
        self.works()
            .filter(move |work| work.scope == *scope)
            .flat_map(|work| match &work.ask {
                Ask::Change(change) => std::slice::from_ref(change),
                Ask::Pick { value, .. } => value.as_slice(),
                Ask::PassOn(_) | Ask::Follow { .. } | Ask::Keep(_) => &[],
            })
    }

    /// Whether `machine`, where machines may sync, hasn't yet said if it
    /// syncs, so that a change to it could be an override unawares.
    pub(crate) fn is_reading(&self, machine: &MachineId, cx: &App) -> bool {
        let loading = |machine: &Machine| matches!(machine.reach, Reach::Loading);
        self.may_sync(machine, cx) && self.machine(machine).is_some_and(loading)
    }

    /// Whether `machine` may sync as long as it hasn't said: machines do, or
    /// it left a stop unanswered.
    fn may_sync(&self, machine: &MachineId, cx: &App) -> bool {
        let setup = self.setup.read(cx);
        setup.shows_on(&self.overview, cx) || setup.is_unanswered(machine)
    }

    /// Whether `machine` has answered if it syncs, or can't.
    pub(crate) fn knows(&self, machine: &MachineId) -> bool {
        self.machine(machine)
            .is_some_and(|machine| !matches!(machine.reach, Reach::Loading))
    }

    /// Whether machines sync, so that there is a page of all machines. Also
    /// while all of them reconnect, when it has no settings.
    pub(crate) fn has_page_of_all(&self) -> bool {
        !self.syncing.is_empty() || !self.returning.is_empty()
    }

    /// The machines that synced, and haven't said if they still do since
    /// their connection dropped.
    pub(crate) fn returning(&self) -> impl Iterator<Item = &Machine> {
        self.returning.iter().filter_map(|id| self.machine(id))
    }

    /// The machines that sync, in Rho UI's order.
    pub(crate) fn syncing(&self) -> impl Iterator<Item = &Machine> {
        self.overview
            .machines()
            .iter()
            .filter(|machine| self.syncing.contains(&machine.id))
    }

    /// The machines that sync but that Rho UI doesn't reach by itself, by
    /// name.
    pub(crate) fn unlisted(&self) -> &[String] {
        &self.unlisted
    }

    pub(crate) fn overview(&self) -> &Overview {
        &self.overview
    }

    /// The machines that sync, over which changes are made.
    pub(crate) fn synced(&self) -> &Overview {
        &self.synced
    }

    /// Whether a machine that syncs answers now.
    pub(crate) fn is_any_awake(&self) -> bool {
        self.syncing.iter().any(|machine| self.is_awake(machine))
    }

    /// Why `machine` can't say whether it syncs, where it may: a change to it
    /// could be an override unawares.
    pub(crate) fn unreadable(&self, machine: &MachineId, cx: &App) -> Option<&str> {
        let known = self.machine(machine)?;
        match &known.reach {
            Reach::Unreadable(why) if self.may_sync(&known.id, cx) => Some(why),
            _ => None,
        }
    }

    /// One machine as it was last read.
    pub(crate) fn machine(&self, machine: &MachineId) -> Option<&Machine> {
        machine_of(&self.overview, machine)
    }

    /// Whether `machine` answers now, so that it can take a change.
    pub(crate) fn is_awake(&self, machine: &MachineId) -> bool {
        self.machine(machine).is_some_and(answers)
    }

    /// Why `machine`, which answers, doesn't say what it has.
    fn trouble(&self, machine: &MachineId) -> Option<Trouble> {
        self.machine(machine)?.reach.reading()?.trouble()
    }

    /// What `scope` shows. `None` for a machine that doesn't sync, and while
    /// no machine that does has answered.
    pub(crate) fn settings(&self, scope: &Scope) -> Option<&AgentSettings> {
        let mut shown = self.shown.iter();
        shown
            .find(|(shown, _)| shown == scope)
            .map(|(_, settings)| settings)
    }

    /// What each machine has of setting `key`, or of the group it is in;
    /// `None` for one that doesn't sync.
    pub(crate) fn row(&self, key: &SettingKey) -> Option<&Row> {
        row_of(&self.rows, key)
    }

    /// What a person settles `row` with, if that is on them: each value
    /// chosen apart, and each that a machine joined with.
    pub(crate) fn offers(&self, row: &Row) -> Option<Offers> {
        let sides = match &row.shared {
            Shared::Separate => return None,
            Shared::Value(side) => std::slice::from_ref(side),
            Shared::Conflict(sides) => sides,
        };
        let offer = |side: &Side| Offer {
            value: side.value.clone(),
            from: side
                .from
                .iter()
                .map(|daemon| self.overview.name_of(daemon))
                .collect(),
        };
        let mut offers = Offers {
            values: sides.iter().map(offer).collect(),
            unanswered: Vec::new(),
            on: Vec::new(),
        };
        for held in &row.machines {
            let machine = self.machine(&held.machine).filter(|known| answers(known));
            let Some((machine, value)) = machine.zip(held.local()) else {
                continue;
            };
            let Some(reading) = machine.reach.reading() else {
                continue;
            };
            let mut values = offers.values.iter();
            let known = values.position(|offer| reading.same(&offer.value, value));
            match held.standing {
                Standing::Unanswered => {
                    let name = machine.name.clone();
                    match known {
                        Some(ix) => offers.values[ix].from.push(name),
                        None => offers.values.push(Offer {
                            value: value.clone(),
                            from: vec![name],
                        }),
                    }
                    offers.unanswered.push(held.machine.clone());
                }
                Standing::Synced => {}
                // Named beside the value it has. Rho doesn't say of any other
                // whether that is an override, which must stay.
                Standing::Conflict
                    if known
                        .and_then(|ix| sides.get(ix))
                        .zip(machine.daemon())
                        .is_some_and(|(side, daemon)| side.from.contains(daemon)) => {}
                _ => continue,
            }
            offers.on.push((held.machine.clone(), value.clone()));
        }
        (offers.values.len() > 1).then_some(offers)
    }

    /// Whether a change to `key` in `scope` goes through here, not to one
    /// machine's `config.toml` alone. That is for the setting to say: a
    /// machine that can't tell what it has still syncs it.
    pub(crate) fn holds(&self, scope: &Scope, key: &SettingKey) -> bool {
        let settings = self.settings(scope);
        settings
            .and_then(|settings| settings.spec(key))
            .is_some_and(syncs)
    }

    /// Whether `key` has no value for all machines to show in `scope`: they
    /// keep it separately, or in conflict.
    pub(crate) fn lacks_one_value(&self, scope: &Scope, key: &SettingKey) -> bool {
        *scope == Scope::All
            && !self.on_their_way(scope).any(|change| change.key() == key)
            && self
                .row(key)
                .is_some_and(|row| !matches!(row.shared, Shared::Value(_)))
    }

    /// Whether something asked of `item` is on its way.
    pub(crate) fn is_busy(&self, item: &SettingKey) -> bool {
        self.works().any(|work| work.item == *item)
    }

    /// Whether a change of the permission mode, or of what goes with it, is
    /// on its way.
    pub(crate) fn is_changing_mode(cx: &App) -> bool {
        let changes = cx.try_global::<AppChanges>();
        changes.is_some_and(|changes| {
            let mode = SettingKey::new(PERMISSION_MODE);
            changes.0.read(cx).is_busy(&mode)
        })
    }

    /// What describes setting `key`: the first machine that knows it.
    pub(crate) fn describes(&self, key: &SettingKey) -> Option<&Reading> {
        let mut readings = self.syncing().filter_map(|machine| machine.reach.reading());
        readings.find(|reading| reading.spec(key).is_some())
    }

    /// Why the last changes made here didn't land as made.
    pub(crate) fn problems(&self) -> &Problems<Scope> {
        &self.problems
    }

    /// Says why a change to `problem`'s setting in `scope` didn't land as
    /// made, until the next one.
    pub(crate) fn set_problem(
        &mut self,
        scope: &Scope,
        problem: Problem,
        cx: &mut Context<'_, Self>,
    ) {
        self.problems.set(scope, problem);
        cx.notify();
    }

    /// Gives up on what was typed for `key` in `scope` and isn't saved.
    pub(crate) fn give_up(&mut self, scope: &Scope, key: &SettingKey, cx: &mut Context<'_, Self>) {
        if self.problems.give_up(scope, key) {
            cx.notify();
        }
    }

    /// Makes `change` in `scope`: for all machines, or as the one machine's
    /// override. One to a setting the machines keep separately, or that turns
    /// on Bypass for all, asks first ([`Self::take_question`]). Returns whether it was made, not asked.
    pub(crate) fn change(
        &mut self,
        scope: &Scope,
        change: SettingChange,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let key = change.key();
        // One that still waits is replaced, so what was agreed to with it is
        // no answer for this one.
        let sent = self.in_flight.iter().any(|(work, _)| {
            work.scope == *scope && matches!(&work.ask, Ask::Change(sent) if sent.key() == key)
        });
        let row = self.row(key);
        let is_separate = row.is_some_and(|row| matches!(row.shared, Shared::Separate));
        // What is on its way may have turned Bypass off since it was seen.
        let again = sent && self.is_bypass(&vec![change.clone()]);
        let work = self.changing(scope, change);
        if let Some(why) = self.why_unused(&work) {
            self.refuse(work, why, cx);
            return true;
        }
        let asks = if *scope != Scope::All {
            Asks::Nothing
        } else if again || self.turns_on_bypass(&work) {
            Asks::Bypass
        } else if is_separate && !sent {
            Asks::Changes
        } else {
            Asks::Nothing
        };
        self.send_or_ask(work, asks, cx)
    }

    /// Sends `work`, or puts what it `asks` first. Returns whether it is
    /// done with, not asked about.
    fn send_or_ask(&mut self, work: Work, asks: Asks, cx: &mut Context<'_, Self>) -> bool {
        let said = match asks {
            Asks::Nothing => None,
            Asks::Changes | Asks::Bypass => says(&work),
        };
        let Some((label, value, changes)) = said else {
            if asks == Asks::Bypass {
                // Never unsaid: the machines aren't as the person saw them.
                self.refuse(work, &moved(), cx);
            } else {
                // With nothing left to ask about, sending it says so.
                self.send(work, cx);
            }
            return true;
        };
        let along = self.goes_along(&work);
        let wanted = work.wanted(&work.seen.row(&work.item));
        let later = wanted.as_ref().map(|wanted| self.changes_later(wanted));
        let mut later = later.unwrap_or_default();
        if along.is_some() {
            // It names those by itself.
            later.retain(|later| later.how != Later::Chooses);
        }
        let work = Work {
            agreed: wanted,
            ..work
        };
        self.question = Some(Question {
            label,
            value,
            changes,
            later,
            turns_on_bypass: asks == Asks::Bypass,
            along,
            work,
        });
        cx.notify();
        false
    }

    /// Says at its setting that `work` isn't done, and `why`.
    fn refuse(&mut self, work: Work, why: &str, cx: &mut Context<'_, Self>) {
        let tried = match work.ask {
            Ask::Change(change) => Tried::Change(change),
            _ => Tried::Answer(Vec::new()),
        };
        let problem = Problem {
            key: work.key,
            why: not_saved(why),
            tried,
        };
        self.set_problem(&work.scope, problem, cx);
    }

    /// What sharing `wanted` changes on the machines that don't answer now.
    fn changes_later(&self, wanted: &Wanted) -> Vec<LaterChanges> {
        let new = NewValue {
            item: wanted.item.clone(),
            value: wanted.value.clone(),
            settings: Vec::new(),
        };
        // Over every machine: one that stopped says so itself.
        self.overview.changes_later(&[new])
    }

    /// Why `work` would share a first value that no machine uses, if so:
    /// each that answers keeps its own, and as far as is known so does each
    /// that is away.
    fn why_unused(&self, work: &Work) -> Option<&'static str> {
        let row = work.seen.row(&work.item);
        // Over a change on its way it may take that back.
        if !matches!(row.shared, Shared::Separate) || self.is_busy(&work.item) {
            return None;
        }
        first_value(&work.seen, &row)?.kept_by?;
        let wanted = work.wanted(&row)?;
        if !self.changes_later(&wanted).is_empty() || !self.users(&row, &wanted).is_empty() {
            return None;
        }
        let mut machines = row.machines.iter();
        let each_keeps = machines.all(|held| held.standing == Standing::Override);
        Some(if each_keeps {
            EVERY_ONE_KEEPS
        } else {
            CHANGES_NONE
        })
    }

    /// The machines that don't answer and may use `wanted`, a first value
    /// for `row`, as nothing says that they keep their own: by name.
    fn users(&self, row: &Row, wanted: &Wanted) -> Vec<String> {
        let later = self.changes_later(wanted).into_iter();
        let mut users: Vec<String> = later
            .filter(|later| later.how == Later::Chooses)
            .flat_map(|later| later.machines)
            .collect();
        // One that has the value already goes on to follow it.
        for held in &row.machines {
            let machine = self.machine(&held.machine);
            let away = machine.filter(|machine| {
                held.standing == Standing::Separate && matches!(machine.reach, Reach::Asleep(_))
            });
            if let Some(machine) = away.filter(|machine| !users.contains(&machine.name)) {
                users.push(machine.name.clone());
            }
        }
        users
    }

    /// Whether `problem`, at a setting of all machines, says why a value
    /// would go unused though that has changed since.
    fn is_used_since(&self, problem: &Problem) -> bool {
        let Tried::Change(change) = &problem.tried else {
            return false;
        };
        let is = |why: &str| problem.why == not_saved(why);
        if !is(EVERY_ONE_KEEPS) && !is(CHANGES_NONE) {
            return false;
        }
        let work = self.changing(&Scope::All, change.clone());
        let row = work.seen.row(&work.item);
        // Not known while no machine answers, or one is still to say.
        let is_known = !matches!(row.shared, Shared::Separate)
            || (!self.is_busy(&work.item) && first_value(&work.seen, &row).is_some());
        is_known && !self.why_unused(&work).is_some_and(is)
    }

    /// What `work` shares, if each machine that answers keeps its own.
    fn goes_along(&self, work: &Work) -> Option<Along> {
        let (Ask::Change(change), Scope::All) = (&work.ask, &work.scope) else {
            return None;
        };
        let row = work.seen.row(&work.item);
        if !matches!(row.shared, Shared::Separate) {
            return None;
        }
        let kept_by = first_value(&work.seen, &row)?.kept_by?;
        let machine = machine_of(&work.seen, &kept_by)?;
        let reading = machine.reach.reading()?;
        let wanted = work.wanted(&row)?;
        let users = self.users(&row, &wanted);
        let mut value = wanted.value.clone();
        // All of it, but what is unset everywhere, as far as every machine was
        // read.
        let theirs: Vec<_> = row.machines.iter().filter_map(Held::local).collect();
        let is_read = |name: &String| {
            let mut machines = work.seen.machines().iter();
            machines.any(|known| known.name == *name && known.reach.reading().is_some())
        };
        let later = self.changes_later(&wanted);
        let all_read =
            users.iter().all(is_read) && later.iter().all(|later| later.how != Later::Unread);
        value.retain(|member| {
            let key = member.key();
            let new = reading.value_of(&vec![member.clone()], key).cloned();
            let differs = |other: &&SharedValue| reading.value_of(other, key) != new.as_ref();
            !all_read || *key == row.item || new.is_some() || theirs.iter().any(differs)
        });
        // Beside what the others have, so that another provider shows, and
        // beside nothing, so that each setting does.
        let nothing = SharedValue::new();
        let others: Vec<_> = theirs.iter().copied().chain([&nothing]).collect();
        let what = format!(
            "{} {}",
            reading.label(&row.item),
            reading.text_of(&row.item, &value, &wanted.value, &others)
        );
        value.retain(|member| member.key() != change.key());
        let from = (!value.is_empty()).then(|| {
            let text = reading.text_of(&row.item, &value, &wanted.value, &others);
            format!("From {}: {text}", machine.name)
        });
        Some(Along { what, from, users })
    }

    /// Whether `value` is Bypass on any machine that syncs, as their
    /// defaults may differ.
    fn is_bypass(&self, value: &SharedValue) -> bool {
        let mut readings = self.syncing().filter_map(|machine| machine.reach.reading());
        readings.any(|reading| reading.is_bypass(value))
    }

    /// Whether `work`, for all machines, puts one in Bypass that isn't, as
    /// each reads the values itself: one that changes now, or one that gets
    /// the shared value later. Without a shared value before, nothing says
    /// that of a machine that doesn't answer, so that counts. What one that
    /// was never read makes of the values is judged by another.
    fn turns_on_bypass(&self, work: &Work) -> bool {
        let row = work.seen.row(&work.item);
        let Some(wanted) = work.wanted(&row) else {
            return false;
        };
        self.syncing().any(|machine| {
            let reading = machine.reach.reading();
            let Some(reading) = reading.or_else(|| self.describes(&row.item)) else {
                return false;
            };
            let on = wanted.on.iter().find(|(id, _)| *id == machine.id);
            let before = match &row.shared {
                Shared::Value(side) => Some(on.map_or(&side.value, |(_, before)| before)),
                Shared::Separate | Shared::Conflict(_) => None,
            };
            reading.turns_on_bypass(before, &wanted.value)
        })
    }

    /// The work that makes `change` in `scope` over the machines as they are
    /// now, for [`Self::send`].
    pub(crate) fn changing(&self, scope: &Scope, change: SettingChange) -> Work {
        let key = change.key().clone();
        self.work(scope, &key, Ask::Change(change))
    }

    /// What resetting `keys` for all machines changes on those that don't
    /// answer now.
    pub(crate) fn resets_later(&self, keys: &[SettingKey]) -> Vec<LaterChanges> {
        let mut values: Vec<NewValue> = Vec::new();
        for key in keys {
            let Some(row) = self.row(key) else {
                continue;
            };
            let reset = SettingChange::Reset { key: key.clone() };
            let label = self.describes(key).map(|reading| reading.label(key));
            let group = values.iter_mut().find(|new| new.item == row.item);
            if let Some(new) = group {
                if let Some(member) = new.value.iter_mut().find(|member| member.key() == key) {
                    *member = reset;
                }
                new.settings.extend(label);
            } else if let Some(wanted) = for_all(&self.synced, row, &reset) {
                values.push(NewValue {
                    item: wanted.item,
                    value: wanted.value,
                    settings: label.into_iter().collect(),
                });
            }
        }
        self.overview.changes_later(&values)
    }

    /// What to ask the person before a change is made, once.
    pub(crate) fn take_question(&mut self) -> Option<Question> {
        self.question.take()
    }

    /// Makes the change of `question`, as the person confirmed it. While
    /// nothing is shared that is over the machines as they are now, as Rho
    /// doesn't refuse it when one keeps its values since: [`Work::send`] does.
    pub(crate) fn confirm(&mut self, question: Question, cx: &mut Context<'_, Self>) {
        let mut work = question.work;
        if matches!(self.synced.row(&work.item).shared, Shared::Separate) {
            work.seen = self.synced.clone();
            if let Some(why) = self.why_unused(&work) {
                self.refuse(work, why, cx);
                return;
            }
        }
        self.send(work, cx);
    }

    /// Settles `key` on `value`, one of [`Offers`], for the machines `on`.
    /// Bypass asks first ([`Self::take_question`]).
    pub(crate) fn pick(
        &mut self,
        key: &SettingKey,
        value: SharedValue,
        on: Vec<(MachineId, SharedValue)>,
        cx: &mut Context<'_, Self>,
    ) {
        let (work, asks) = self.picking(key, value, on);
        self.send_or_ask(work, asks, cx);
    }

    /// Whether [`Self::pick`] with these asks first.
    pub(crate) fn asks_to_pick(
        &self,
        key: &SettingKey,
        value: &SharedValue,
        on: &[(MachineId, SharedValue)],
    ) -> bool {
        self.picking(key, value.clone(), on.to_vec()).1 != Asks::Nothing
    }

    fn picking(
        &self,
        key: &SettingKey,
        value: SharedValue,
        on: Vec<(MachineId, SharedValue)>,
    ) -> (Work, Asks) {
        let work = self.work(&Scope::All, key, Ask::Pick { value, on });
        let asks = if self.turns_on_bypass(&work) {
            Asks::Bypass
        } else {
            Asks::Nothing
        };
        (work, asks)
    }

    /// Passes the shared value of `key` on again, for `machine` to have. The
    /// answer shows in `scope`.
    pub(crate) fn pass_on(
        &mut self,
        (scope, key): (&Scope, &SettingKey),
        machine: MachineId,
        cx: &mut Context<'_, Self>,
    ) {
        let work = self.work(scope, key, Ask::PassOn(machine));
        self.send(work, cx);
    }

    /// The work that has `machine` use the shared value of `key`'s group,
    /// over the machines as they are now, for [`Self::send`]. `agreed` is
    /// what the person sees that allow there. The answer shows in `scope`.
    pub(crate) fn following(
        &self,
        (scope, key): (&Scope, &SettingKey),
        machine: MachineId,
        agreed: Vec<Effect>,
    ) -> Work {
        self.work(scope, key, Ask::Follow { machine, agreed })
    }

    /// Has each of `machines` keep what it has of `key`'s group as its
    /// override. The answer shows in `scope`.
    pub(crate) fn keep(
        &mut self,
        (scope, key): (&Scope, &SettingKey),
        machines: Vec<MachineId>,
        cx: &mut Context<'_, Self>,
    ) {
        let work = self.keeping((scope, key), machines);
        self.send(work, cx);
    }

    /// The work of [`Self::keep`] over the machines as they are now, for
    /// [`Self::send`].
    pub(crate) fn keeping(
        &self,
        (scope, key): (&Scope, &SettingKey),
        machines: Vec<MachineId>,
    ) -> Work {
        self.work(scope, key, Ask::Keep(machines))
    }

    fn work(&self, scope: &Scope, key: &SettingKey, ask: Ask) -> Work {
        Work {
            scope: scope.clone(),
            key: key.clone(),
            item: self.row(key).map_or(key, |row| &row.item).clone(),
            ask,
            seen: self.synced.clone(),
            agreed: None,
        }
    }

    /// Makes `work`, once those before it returned. A change replaces one to
    /// the same setting that still waits.
    pub(crate) fn send(&mut self, work: Work, cx: &mut Context<'_, Self>) {
        self.problems.drop(&work.scope, &work.key);
        if matches!(work.ask, Ask::Change(_)) {
            self.waiting.retain(|waiting| {
                waiting.scope != work.scope
                    || waiting.key != work.key
                    || !matches!(waiting.ask, Ask::Change(_))
            });
        }
        self.waiting.push_back(work);
        self.send_next(cx);
        self.show(cx);
        cx.notify();
    }

    /// Sends what waits for nothing before it.
    fn send_next(&mut self, cx: &mut Context<'_, Self>) {
        let mut waiting = VecDeque::new();
        for work in std::mem::take(&mut self.waiting) {
            let mut before = self.in_flight.iter().map(|(work, _)| work).chain(&waiting);
            if before.any(|before| before.item == work.item) {
                waiting.push_back(work);
                continue;
            }
            let send = work.send(self.setup.read(cx).daemons_in_time(cx));
            let why = work.why_not();
            let item = work.item.clone();
            let run = cx.spawn(async move |this, cx| {
                let outcome = match send {
                    Some(send) => send.await,
                    None => Outcome::failed(&why),
                };
                let _ = this.update(cx, |this, cx| this.sent(&item, outcome, cx));
            });
            self.in_flight.push((work, run));
        }
        self.waiting = waiting;
    }

    /// Takes in what came of the change to `item` on its way, then sends the
    /// next. One that [builds on](Work::builds_on) it goes on from what the
    /// machines answered to this one, and from nothing else they changed
    /// since, or fails with it.
    fn sent(&mut self, item: &SettingKey, outcome: Outcome, cx: &mut Context<'_, Self>) {
        let mut in_flight = self.in_flight.iter();
        let Some(ix) = in_flight.position(|(work, _)| work.item == *item) else {
            return;
        };
        let (work, _run) = self.in_flight.swap_remove(ix);
        let answered = outcome.items;
        self.setup.update(cx, |setup, cx| {
            for (machine, item) in &answered {
                setup.took(machine, item.clone(), cx);
            }
        });
        if let Some(why) = outcome.failed {
            let now = self.setup.read(cx).overview(cx);
            let now = self.only_synced(&now).row(&work.item);
            let waiting = std::mem::take(&mut self.waiting);
            let (lost, waiting): (VecDeque<_>, _) =
                waiting.into_iter().partition(|next| next.builds_on(&work));
            self.waiting = waiting;
            let lost: Vec<Work> = std::iter::once(work).chain(lost).collect();
            if let Some(lost) = changes_lost(&lost).filter(|_| outcome.dropped) {
                // The page may be closed by now, and the machine's settings
                // no longer show.
                self.rho_settings.update(cx, |_, cx| cx.emit(lost));
            }
            for work in lost {
                let tried = match work.ask {
                    Ask::Change(change) => Tried::Change(change),
                    // What it answered is gone from the screen, which says
                    // more than that it came too late.
                    _ if !stays(&work.seen.row(&work.item), &now, &outcome.by) => continue,
                    _ => Tried::Answer(outcome.by.clone()),
                };
                let problem = Problem {
                    key: work.key,
                    why: why.clone(),
                    tried,
                };
                self.set_problem(&work.scope, problem, cx);
            }
        } else {
            let mut answered = answered;
            answered.retain(|(machine, _)| !outcome.refused.contains(machine));
            for next in &mut self.waiting {
                if next.builds_on(&work) {
                    next.seen = with_answers(&next.seen, &answered);
                }
            }
        }
        self.send_next(cx);
        self.refresh(cx);
    }
}

/// The settings of `lost`, changes to one machine whose connection dropped.
fn changes_lost(lost: &[Work]) -> Option<ChangesLost> {
    let Scope::One(machine) = &lost.first()?.scope else {
        return None;
    };
    let mut labels: Vec<SharedString> = Vec::new();
    let there = lost
        .iter()
        .filter(|work| work.scope == Scope::One(machine.clone()));
    for work in there {
        let known = machine_of(&work.seen, machine).and_then(|known| known.reach.reading());
        if let (Ask::Change(_), Some(reading)) = (&work.ask, known) {
            let label = reading.label(&work.key).into();
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
    }
    (!labels.is_empty()).then(|| ChangesLost {
        machine: machine.clone(),
        labels,
    })
}

fn row_of<'a>(rows: &'a [Row], key: &SettingKey) -> Option<&'a Row> {
    rows.iter().find(|row| row.members.contains(key))
}

/// Whether `machines` stand in `now` as they did in `before`; with none, all
/// of the row.
fn stays(before: &Row, now: &Row, machines: &[MachineId]) -> bool {
    if machines.is_empty() {
        return before.machines == now.machines;
    }
    let stand = |row, machine| held_on(row, machine).map(|held| (&held.standing, held.local()));
    let mut machines = machines.iter();
    machines.all(|machine| stand(before, machine) == stand(now, machine))
}

/// `machine` as `overview` has it.
fn machine_of<'a>(overview: &'a Overview, machine: &MachineId) -> Option<&'a Machine> {
    let mut machines = overview.machines().iter();
    machines.find(|known| known.id == *machine)
}

/// `seen`, with what machines `answered` since to a change made there.
fn with_answers(seen: &Overview, answered: &[(MachineId, SharedItem)]) -> Overview {
    let mut machines = seen.machines().to_vec();
    for (id, item) in answered {
        let mut machines = machines.iter_mut();
        if let Some(Reach::Read(reading)) = machines
            .find(|machine| machine.id == *id)
            .map(|machine| &mut machine.reach)
        {
            reading.take(item.clone());
        }
    }
    Overview::new(machines)
}

fn answers(machine: &Machine) -> bool {
    matches!(machine.reach, Reach::Read(_))
}

/// What `machine` has of `row`.
pub(crate) fn held_on<'a>(row: &'a Row, machine: &MachineId) -> Option<&'a Held> {
    row.machines.iter().find(|held| held.machine == *machine)
}

/// Shows `changes` in `settings`, but for those they have already: what the
/// daemon said of one says more, as which default it works out.
fn overlay<'a>(settings: &mut AgentSettings, changes: impl IntoIterator<Item = &'a SettingChange>) {
    for change in changes {
        let has = match change {
            SettingChange::Set { key, value } => {
                settings.is_set(key) && settings.value(key) == Some(value)
            }
            SettingChange::Reset { key } => !settings.is_set(key),
        };
        if !has {
            settings.change(change);
        }
    }
}

impl Work {
    /// The value for all machines this makes of `row`, its group, if it is
    /// for all.
    fn wanted(&self, row: &Row) -> Option<Wanted> {
        match &self.ask {
            Ask::Change(change) if self.scope == Scope::All => for_all(&self.seen, row, change),
            Ask::Pick { value, on } => Some(Wanted {
                item: row.item.clone(),
                value: value.clone(),
                on: on.clone(),
            }),
            _ => None,
        }
    }

    /// Whether this was made over what `before`, sent first, makes of the
    /// same group. One machine's override says nothing of another's.
    fn builds_on(&self, before: &Self) -> bool {
        let is_for_all = self.scope == Scope::All || before.scope == Scope::All;
        self.item == before.item && (is_for_all || self.scope == before.scope)
    }

    /// The call that asks this of `daemons`, over what the person saw;
    /// `None` if that leaves nothing of the kind to ask.
    fn send(&self, daemons: Daemons) -> Option<LocalBoxFuture<'static, Outcome>> {
        let row = self.seen.row(&self.item);
        let held = |machine: &MachineId| held_on(&row, machine);
        match (&self.ask, &self.scope) {
            (Ask::Change(_), Scope::All) => {
                let wanted = self.wanted(&row)?;
                // The first value shared takes a yes to all of it. Any that
                // was asked about is made as the question had it, also after
                // another change to its group.
                let is_first = matches!(row.shared, Shared::Separate);
                let is_agreed = match &self.agreed {
                    Some(agreed) if is_first => *agreed == wanted,
                    Some(agreed) => agreed.value == wanted.value,
                    None => !is_first,
                };
                if !is_agreed {
                    return None;
                }
                Some(self.for_all(wanted, None, daemons))
            }
            (Ask::Change(change), Scope::One(machine)) => {
                let params = held(machine)?.only_here(change)?;
                Some(on_one(machine, &daemons, move |daemon| async move {
                    daemon.override_setting(&params).await
                }))
            }
            (Ask::Pick { .. }, _) => {
                let wanted = self.wanted(&row)?;
                let seen = self.seen.clone();
                let picked = async move {
                    let settled = use_on(&seen, &daemons, &wanted).await;
                    Outcome::of_pick(settled, &seen, &wanted)
                };
                Some(picked.boxed_local())
            }
            (Ask::PassOn(machine), _) => {
                let Shared::Value(side) = &row.shared else {
                    return None;
                };
                let wanted = Wanted {
                    item: row.item.clone(),
                    value: side.value.clone(),
                    on: Vec::new(),
                };
                Some(self.for_all(wanted, Some(machine.clone()), daemons))
            }
            (Ask::Follow { machine, agreed }, _) => {
                let params = held(machine)?.follow(agreed.clone())?;
                Some(on_one(machine, &daemons, move |daemon| async move {
                    daemon.follow_shared(&params).await
                }))
            }
            (Ask::Keep(machines), _) => {
                let kept = machines.iter().cloned().map(|machine| {
                    let params = held(&machine).and_then(Held::keep);
                    let name = machine_of(&self.seen, &machine).map(|known| known.name.clone());
                    let ask = params.map(|params| {
                        on_one(&machine, &daemons, move |daemon| async move {
                            daemon.override_setting(&params).await
                        })
                    });
                    async move {
                        let outcome = match ask {
                            Some(ask) => ask.await,
                            None => Outcome::failed(&moved()),
                        };
                        (machine, name.unwrap_or_default(), outcome)
                    }
                });
                let kept = join_all(kept.collect::<Vec<_>>());
                Some(async move { Outcome::of_each(kept.await) }.boxed_local())
            }
        }
    }

    /// Why [`Self::send`] had nothing to ask.
    fn why_not(&self) -> String {
        let Scope::One(machine) = &self.scope else {
            return match self.agreed {
                Some(_) => "settings changed since you were asked. Try again".to_owned(),
                None => moved(),
            };
        };
        let reading = machine_of(&self.seen, machine).and_then(|known| known.reach.reading());
        match reading.and_then(Reading::trouble) {
            Some(Trouble::Saving) => "config.toml is being saved. Try again".to_owned(),
            Some(Trouble::Unreadable(why)) => why,
            Some(Trouble::UpdateRequired) => "Rho UI update required".to_owned(),
            None => {
                let row = self.seen.row(&self.item);
                let has = held_on(&row, machine).and_then(Held::local);
                if reading.is_some() && has.is_none() {
                    "Rho doesn't say what this setting is there".to_owned()
                } else {
                    moved()
                }
            }
        }
    }

    /// Has all machines use `wanted`; `asked` is the one a person did it for.
    fn for_all(
        &self,
        wanted: Wanted,
        asked: Option<MachineId>,
        daemons: Daemons,
    ) -> LocalBoxFuture<'static, Outcome> {
        let seen = self.seen.clone();
        async move { Outcome::of_all(use_on(&seen, &daemons, &wanted).await, asked.as_ref()) }
            .boxed_local()
    }
}

/// Asks `machine` alone.
fn on_one<F>(
    machine: &MachineId,
    daemons: &Daemons,
    ask: impl FnOnce(Daemon) -> F + 'static,
) -> LocalBoxFuture<'static, Outcome>
where
    F: Future<Output = Result<SharedItem, Refusal>>,
{
    let machine = machine.clone();
    let daemon = daemons.get(&machine).cloned();
    let ask = async move {
        let answer = match daemon {
            Some(daemon) => ask(daemon).await,
            None => Err(Refusal::Failed(DaemonError::Closed)),
        };
        match answer {
            Ok(item) => Outcome {
                items: vec![(machine, item)],
                ..Outcome::default()
            },
            Err(why) => Outcome {
                by: vec![machine],
                dropped: matches!(
                    why,
                    Refusal::Failed(DaemonError::Closed | DaemonError::Stopping(_))
                ),
                ..Outcome::failed(&refusal_words(&why))
            },
        }
    };
    ask.boxed_local()
}

/// The value for all machines that `change` makes of `row`, and the machines
/// the page says change to it: those that have the shared one, or while none
/// is shared, every one that nobody had keep its own. One that waits for an
/// approval isn't among them, as the person may have changed another setting
/// of its group.
fn for_all(overview: &Overview, row: &Row, change: &SettingChange) -> Option<Wanted> {
    let (mut value, on) = match &row.shared {
        Shared::Value(side) => (
            side.value.clone(),
            awake(overview, row, |held| held.standing == Standing::Synced),
        ),
        Shared::Separate => {
            let first = first_value(overview, row)?;
            (first.value, first.on)
        }
        Shared::Conflict(_) => return None,
    };
    *value
        .iter_mut()
        .find(|member| member.key() == change.key())? = change.clone();
    Some(Wanted {
        item: row.item.clone(),
        value,
        on,
    })
}

/// What the first value shared of a group is made from.
struct First {
    value: SharedValue,
    /// The machines that change to it, as [`for_all`] has them.
    on: Vec<(MachineId, SharedValue)>,
    /// The machine that keeps `value` for itself, if it is from one that does.
    kept_by: Option<MachineId>,
}

/// Whose value of `row`, which no machine shares, goes along with a change of
/// one of its settings: that of the first machine that answers and that
/// nobody had keep its own. Only when each keeps its own is it from the first
/// of those, which [`goes_along`] tells.
fn first_value(overview: &Overview, row: &Row) -> Option<First> {
    let on = awake(overview, row, |held| held.standing == Standing::Separate);
    if let Some((_, value)) = on.first() {
        return Some(First {
            value: value.clone(),
            on,
            kept_by: None,
        });
    }
    let kept = awake(overview, row, |held| held.standing == Standing::Override);
    let (machine, value) = kept.into_iter().next()?;
    Some(First {
        value,
        on,
        kept_by: Some(machine),
    })
}

/// The machines of `row` that answer now and that `which` holds for, each
/// with its value.
fn awake(
    overview: &Overview,
    row: &Row,
    which: impl Fn(&Held) -> bool,
) -> Vec<(MachineId, SharedValue)> {
    row.machines
        .iter()
        .filter(|held| which(held) && machine_of(overview, &held.machine).is_some_and(answers))
        .filter_map(|held| Some((held.machine.clone(), held.local()?.clone())))
        .collect()
}

/// The label, the value and the changes a [`Question`] about `work` names;
/// `None` if it isn't for all machines, or none of them answers.
fn says(work: &Work) -> Option<(String, String, Vec<String>)> {
    let row = work.seen.row(&work.item);
    let wanted = work.wanted(&row)?;
    let reading = |id: &MachineId| {
        let machine = machine_of(&work.seen, id)?;
        Some((machine, machine.reach.reading()?))
    };
    let mut read = work.seen.machines().iter();
    let first = match wanted.on.first() {
        Some((id, _)) => reading(id)?.1,
        // Only machines that get it later.
        None => read.find_map(|machine| machine.reach.reading())?,
    };
    let others: Vec<_> = wanted.on.iter().map(|(_, value)| value).collect();
    let changes = wanted.on.iter().filter_map(|(id, before)| {
        let (machine, reading) = reading(id)?;
        let from = reading.text(&row.item, before, &[&wanted.value]);
        let to = reading.text(&row.item, &wanted.value, &[before]);
        (from != to).then(|| format!("{}: {from} → {to}", machine.name))
    });
    // Of one that is away, only what it had is known.
    let is_first = matches!(row.shared, Shared::Separate);
    let kept = row.machines.iter().filter_map(|held| {
        let keeps = is_first && held.standing == Standing::Override;
        let (machine, reading) = reading(&held.machine).filter(|_| keeps)?;
        answers(machine).then_some(())?;
        let text = reading.text(&row.item, held.local()?, &[&wanted.value]);
        Some(format!("{} keeps {text}", machine.name))
    });
    Some((
        first.label(&row.item),
        first.text(&row.item, &wanted.value, &others),
        changes.chain(kept).collect(),
    ))
}

impl Outcome {
    fn failed(why: &str) -> Self {
        Self {
            failed: Some(not_saved(why)),
            ..Self::default()
        }
    }

    /// Of machines asked each for itself, by name: what one refused is no
    /// reason to forget what the others did.
    fn of_each(each: Vec<(MachineId, String, Self)>) -> Self {
        let alone = each.len() == 1;
        let (mut items, mut failed, mut by) = (Vec::new(), Vec::new(), Vec::new());
        for (machine, name, outcome) in each {
            items.extend(outcome.items);
            if let Some(why) = outcome.failed {
                by.push(machine);
                failed.push(if alone {
                    why.to_string()
                } else {
                    format!("{name}: {why}")
                });
            }
        }
        Self {
            items,
            failed: (!failed.is_empty()).then(|| failed.join("\n").into()),
            by,
            ..Self::default()
        }
    }

    /// Of a value picked for the machines `wanted` names, as `seen`: each
    /// that is still to be asked what it should have says why, but for one
    /// that waits for approval.
    fn of_pick(settled: Vec<Settled>, seen: &Overview, wanted: &Wanted) -> Self {
        let refused = refused(&settled);
        if settled.iter().all(lacks_it) {
            // Nobody has it, so also none that keeps a value of its own.
            return Self::of_all(settled, None);
        }
        let (mut items, mut failed, mut by) = (Vec::new(), Vec::new(), Vec::new());
        for Settled {
            machine,
            item,
            left,
        } in settled
        {
            let is_open = item.as_ref().is_none_or(|item| item.unanswered);
            let is_named = wanted.on.iter().any(|(named, _)| *named == machine);
            let name = machine_of(seen, &machine).map_or("", |known| &known.name);
            let why = match left {
                _ if !is_named => None,
                Some(Left::Refused(why)) => {
                    Some(format!("{name}: {}", not_saved(&refusal_words(&why))))
                }
                Some(Left::Pending(why)) if is_open => {
                    Some(format!("{name}: {}.", pending_words(&why)))
                }
                // Of an approval the setting says so itself, with what
                // reviews it.
                _ => None,
            };
            if let Some(why) = why {
                failed.push(why);
                by.push(machine.clone());
            }
            items.extend(item.map(|item| (machine, item)));
        }
        Self {
            items,
            failed: (!failed.is_empty()).then(|| failed.join("\n").into()),
            by,
            dropped: false,
            refused,
        }
    }

    /// A change is made once one machine has it: the page says which ones
    /// don't yet. One made for the machine `asked` is made once that has it.
    fn of_all(settled: Vec<Settled>, asked: Option<&MachineId>) -> Self {
        let all_refused = refused(&settled);
        let counts: Vec<_> = settled
            .iter()
            .filter(|settled| asked.is_none_or(|asked| settled.machine == *asked))
            .collect();
        if counts.is_empty() {
            return Self::failed(&plain(&DaemonError::Closed.to_string()));
        }
        // The one asked for may only lack what another was to pass on.
        let mut each = counts.iter().copied().chain(&settled);
        let why = each.find_map(|settled| match &settled.left {
            Some(Left::Refused(why)) => Some(why),
            _ => None,
        });
        let failed = why
            .filter(|_| counts.iter().all(|settled| lacks_it(settled)))
            .map(|why| not_saved(&refusal_words(why)));
        let items = settled
            .into_iter()
            .filter_map(|settled| Some((settled.machine, settled.item?)))
            .collect();
        Self {
            items,
            failed,
            by: asked.cloned().into_iter().collect(),
            dropped: false,
            refused: all_refused,
        }
    }
}

fn not_saved(why: &str) -> SharedString {
    format!("Not saved: {}.", why.trim_end_matches('.')).into()
}

/// What is on screen isn't what the machines have.
fn moved() -> String {
    "settings changed elsewhere. Try again".to_owned()
}

fn refusal_words(why: &Refusal) -> String {
    match why {
        Refusal::Moved(_) | Refusal::Unusable(Pending::NotThere) => moved(),
        Refusal::Unusable(why) => pending_words(why).to_string(),
        Refusal::Failed(error) => plain(&error.to_string()),
    }
}
