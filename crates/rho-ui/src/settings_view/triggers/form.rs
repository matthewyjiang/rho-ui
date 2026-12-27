//! Add trigger… and a trigger's Edit…: one dialog over Settings for both,
//! which saves a trigger through its machine's rho (`rho/triggers/save`).
//! It takes the name, the prompt, when it runs and where, and under Advanced
//! what fewer triggers need.
//!
//! rho checks what is saved, runs a new check, and says itself what is wrong,
//! above the buttons. The dialog says only what keeps it from sending
//! anything, and that a new trigger's name is taken: rho would replace that
//! one.

mod view;

use std::{cell::Cell, cmp::Reverse, path::PathBuf};

use chrono::{DateTime, Local, NaiveDateTime};
use gpui_kit::component::{
    date_picker::{DatePickerEvent, DatePickerState},
    input::{InputEvent, InputState, TextareaState},
    select::{SearchableVec, SelectEvent, SelectItem, SelectState},
    time_field::{TimeFieldEvent, TimeFieldState, TimePrecision},
    IndexPath,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, SharedString, Subscription, Window,
};
use rho_ui_core::{
    surface::{FieldKind, Moment},
    Became, Daemon, DaemonInfo, PermissionMode, SessionId, Trigger, TriggerTarget, TriggerTime,
};

use super::TriggersFields;
use crate::{
    machines::{MachineId, SessionKey},
    pull_requests,
    rail::short_id,
    settings_view::{
        configured::form::Tried,
        exit::{self, Exit, Leaves, Loss},
        settle::{self, Reading, Saves, Settles, Trouble, DISCONNECTED},
    },
    triggers::{Triggers, BY_HAND, ONCE_FOUND},
    typed::{waits_while, Waits},
    workspaces::tilde,
};

/// The dialog's width, in rems, as the hook dialog's.
const WIDTH_REMS: f32 = 38.;

/// How many lines the prompt shows, at least and at most.
const PROMPT_ROWS: (usize, usize) = (3, 8);

/// The time of day a new trigger starts from.
const MORNING: &str = "09:00";

/// When a trigger runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Runs {
    Daily,
    Every,
    /// Once, at a set time.
    OnceAt,
    /// Once, as soon as its check prints something.
    OnceFound,
    ByHand,
}

impl Runs {
    fn of(when: Option<&TriggerTime>) -> Self {
        match when {
            Some(TriggerTime::Every { .. }) => Self::Every,
            Some(TriggerTime::Once {
                every_seconds: None,
                ..
            }) => Self::OnceAt,
            Some(TriggerTime::Once { .. }) => Self::OnceFound,
            None => Self::ByHand,
            Some(_) => Self::Daily,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Daily => "Every day",
            Self::Every => "Repeatedly",
            Self::OnceAt => "Once, at a set time",
            Self::OnceFound => ONCE_FOUND,
            Self::ByHand => BY_HAND,
        }
    }

    fn is_once(self) -> bool {
        matches!(self, Self::OnceAt | Self::OnceFound)
    }
}

/// What an interval counts in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    /// Only for a trigger that has it already, as from the command line.
    Seconds,
    Minutes,
    Hours,
    Days,
}

impl Unit {
    fn seconds(self) -> u64 {
        match self {
            Self::Seconds => 1,
            Self::Minutes => 60,
            Self::Hours => 60 * 60,
            Self::Days => 24 * 60 * 60,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Seconds => "seconds",
            Self::Minutes => "minutes",
            Self::Hours => "hours",
            Self::Days => "days",
        }
    }

    /// The largest unit `seconds` is whole in.
    fn of(seconds: u64) -> Self {
        [Self::Days, Self::Hours, Self::Minutes]
            .into_iter()
            .find(|unit| seconds >= unit.seconds() && seconds.is_multiple_of(unit.seconds()))
            .unwrap_or(Self::Seconds)
    }
}

/// Where a trigger's prompt goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goes {
    New,
    Existing,
}

/// What keeps the dialog from saving, each by its field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    NameTaken,
    Interval,
    Moment,
    Check,
    Project,
    Session,
    Limit,
}

/// One choice of a select.
#[derive(Clone)]
struct Choice<T> {
    value: T,
    title: SharedString,
}

impl<T> Choice<T> {
    fn new(value: T, title: impl Into<SharedString>) -> Self {
        Self {
            value,
            title: title.into(),
        }
    }
}

impl<T: Clone + PartialEq + 'static> SelectItem for Choice<T> {
    type Value = T;

    fn value(&self) -> &T {
        &self.value
    }

    fn title(&self) -> SharedString {
        self.title.clone()
    }
}

type Choices<T> = SelectState<SearchableVec<Choice<T>>>;

/// A select of `items`, at `selected` if it is one.
fn choices<T: Clone + PartialEq + 'static>(
    items: Vec<Choice<T>>,
    selected: Option<&T>,
    window: &mut Window,
    cx: &mut Context<'_, Choices<T>>,
) -> Choices<T> {
    let at = items.iter().position(|item| Some(&item.value) == selected);
    let at = at.map(|row| IndexPath::default().row(row));
    SelectState::new(SearchableVec::new(items), at, window, cx)
}

/// Which of the later fields the machine's rho takes.
#[derive(Clone, Copy)]
struct Takes {
    once: bool,
    limit: bool,
    agent_and_mode: bool,
}

impl Takes {
    fn of(daemon: Option<&Daemon>) -> Self {
        let takes = |what: fn(&DaemonInfo) -> bool| daemon.is_some_and(|it| what(it.info()));
        Self {
            once: takes(DaemonInfo::takes_one_time_triggers),
            limit: takes(DaemonInfo::takes_trigger_limit),
            agent_and_mode: takes(DaemonInfo::takes_trigger_agent_and_mode),
        }
    }
}

/// A save as it was sent.
pub(super) struct Sent {
    trigger: Trigger,
    /// The trigger of its name then.
    over: Option<Trigger>,
}

/// The dialog's content.
pub(super) struct TriggerForm {
    triggers: Entity<Triggers>,
    machine: MachineId,
    /// The machine, as a sentence names it.
    place: String,
    takes: Takes,
    /// The trigger edited, or that a save whose answer was lost added.
    base: Option<Trigger>,
    /// Whether an agent added it, which limits its new sessions until a
    /// person saves it.
    is_agents: bool,
    name: Entity<InputState>,
    prompt: Entity<TextareaState>,
    runs: Entity<Choices<Runs>>,
    daily: Entity<TimeFieldState>,
    every: Entity<InputState>,
    unit: Unit,
    once_at: Entity<DatePickerState>,
    /// When the check of one that runs once it finds something first runs.
    checks_from: Entity<DatePickerState>,
    goes: Goes,
    project: Entity<Choices<PathBuf>>,
    session: Entity<Choices<SessionId>>,
    check: Entity<InputState>,
    limit: Entity<InputState>,
    agent: Entity<Choices<Option<String>>>,
    /// Why the agents to choose from couldn't be read.
    agents_unread: Option<SharedString>,
    mode: Entity<Choices<Option<PermissionMode>>>,
    /// Whether Advanced is open.
    advanced: bool,
    /// Whether the user changed anything.
    touched: bool,
    saves: Saves<Sent, &'static str>,
    tried: Tried,
    exit: Exit,
    waits: Waits,
    #[expect(dead_code, reason = "held for their drop, which ends them")]
    edits: Vec<Subscription>,
}

/// Whether the dialog can show all of `trigger`: a newer rho may send what
/// this one has no field for, which a save would lose.
pub(super) fn can_edit(trigger: &Trigger) -> bool {
    let known_time = matches!(
        trigger.when,
        None | Some(
            TriggerTime::Every { .. } | TriggerTime::Daily { .. } | TriggerTime::Once { .. }
        )
    );
    let known_target = matches!(
        trigger.target,
        TriggerTarget::Session { .. } | TriggerTarget::Workspace { .. }
    );
    let mode = trigger.permission_mode;
    known_time && known_target && mode.is_none_or(|it| PermissionMode::from_wire(it).is_some())
}

/// Opens the dialog over Settings, to edit `machine`'s trigger `name`, or to
/// add one.
pub(super) fn open(
    fields: &TriggersFields,
    machine: &MachineId,
    name: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) {
    let place = pull_requests::on(machine);
    let title = match name {
        Some(name) => format!("Edit {name}"),
        None => format!("Add trigger on {place}"),
    };
    let view = cx.new(|cx| TriggerForm::new(fields, machine, name, window, cx));
    let form = view.read(cx);
    let focus = match name {
        Some(_) => form.prompt.focus_handle(cx),
        None => form.name.focus_handle(cx),
    };
    let initial_focus = Cell::new(true);
    exit::open(view, window, cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            focus.focus(window, cx);
        }
        dialog
            .title(title.clone())
            .w(window.rem_size() * WIDTH_REMS)
    });
}

impl Leaves for TriggerForm {
    fn exit(&mut self) -> &mut Exit {
        &mut self.exit
    }

    fn is_saving(&self) -> bool {
        self.saves.is_saving()
    }

    fn unsaved(&self, _: &App) -> Option<Loss> {
        self.touched.then_some(Loss {
            title: "Discard changes?",
            consequence: "This trigger hasn't been saved.",
            confirm: "Discard",
        })
    }

    fn stop(&mut self) {
        self.saves.stop();
    }
}

impl Settles for TriggerForm {
    type Sent = Sent;
    /// The trigger of the name sent.
    type Now = Option<Trigger>;
    type Base = Trigger;
    type Conflict = &'static str;

    const NOUN: &'static str = "trigger";

    fn saves(&mut self) -> &mut Saves<Sent, &'static str> {
        &mut self.saves
    }

    fn look(&self, sent: &Sent, cx: &mut App) -> Option<Reading<Option<Trigger>>> {
        let daemon = self.triggers.read(cx).daemon(&self.machine)?.clone();
        let name = sent.trigger.name.clone();
        Some(cx.spawn(async move |_| {
            match daemon.triggers().await {
                Ok(listed) => Ok(listed
                    .into_iter()
                    .map(|listed| listed.trigger)
                    .find(|trigger| trigger.name == name)),
                Err(why) => Err(why.to_string().into()),
            }
        }))
    }

    fn became(&self, sent: &Sent, now: Option<Trigger>) -> Became<Trigger, &'static str> {
        match now {
            Some(now) if is_same(&now, &sent.trigger) => Became::Landed(now),
            now if now == sent.over => Became::Untouched,
            _ => {
                Became::Conflict("Something else changed this trigger. Close this and look again.")
            }
        }
    }

    fn go_on_from(
        &mut self,
        base: Trigger,
        sent: Sent,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        self.base = Some(base);
        !self
            .draft(cx)
            .is_ok_and(|draft| is_same(&draft, &sent.trigger))
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let trigger = match self.draft(cx) {
            Ok(trigger) => trigger,
            Err(problems) => {
                self.tried = Tried::Yes;
                self.advanced |= problems.contains(&Problem::Limit);
                cx.notify();
                return;
            }
        };
        let triggers = self.triggers.read(cx);
        let Some(daemon) = triggers.daemon(&self.machine).cloned() else {
            settle::say(self, Trouble::Refused(DISCONNECTED.into()), window, cx);
            return;
        };
        let over = triggers.get(&self.machine, &trigger.name);
        let sent = Sent {
            trigger: trigger.clone(),
            over: over.map(|listed| listed.trigger.clone()),
        };
        self.saves
            .keep_lost_if(|lost| lost.trigger.name == sent.trigger.name);
        let answer = cx.spawn(async move |_, _| daemon.save_trigger(trigger).await);
        settle::sent(self, answer, sent, window, cx, |this, (), _, window, cx| {
            exit::close(this, window, cx);
        });
    }
}

/// Whether `a` is `b`, but for a pause, which the list's switch sets.
fn is_same(a: &Trigger, b: &Trigger) -> bool {
    let mut a = a.clone();
    a.paused = b.paused;
    a == *b
}

/// What the fields that need working out start from.
struct Start {
    runs: Runs,
    /// The time of day it runs at every day.
    daily: String,
    seconds: u64,
    once_at: Option<u64>,
    checks_from: Option<u64>,
    path: Option<PathBuf>,
    session: Option<SessionId>,
}

impl Start {
    /// From the trigger edited, or for a new one.
    fn of(trigger: Option<&Trigger>) -> Self {
        let mut start = Self {
            runs: trigger.map_or(Runs::Daily, |it| Runs::of(it.when.as_ref())),
            daily: MORNING.to_owned(),
            seconds: Unit::Hours.seconds(),
            once_at: None,
            checks_from: None,
            path: None,
            session: None,
        };
        let Some(trigger) = trigger else {
            return start;
        };
        match &trigger.when {
            Some(TriggerTime::Daily { at }) => start.daily.clone_from(at),
            Some(TriggerTime::Every { seconds }) => start.seconds = *seconds,
            Some(TriggerTime::Once {
                at,
                every_seconds: Some(seconds),
            }) => {
                start.seconds = *seconds;
                // One that is past has done its part, and rho takes only one
                // to come.
                let now = crate::time::now_unix().unsigned_abs();
                start.checks_from = at.filter(|at| *at > now);
            }
            Some(TriggerTime::Once { at, .. }) => start.once_at = *at,
            _ => {}
        }
        match &trigger.target {
            TriggerTarget::Workspace { path } => start.path = Some(path.clone()),
            TriggerTarget::Session { session } => start.session = Some(session.clone().into()),
            _ => {}
        }
        start
    }
}

impl TriggerForm {
    fn new(
        fields: &TriggersFields,
        machine: &MachineId,
        name: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let triggers = fields.triggers.read(cx);
        let listed = name.and_then(|name| triggers.get(machine, name));
        let is_agents = listed.is_some_and(|listed| listed.added_by.is_some());
        let base = listed.map(|listed| listed.trigger.clone());
        let takes = Takes::of(triggers.daemon(machine));
        let was = base.as_ref();
        let start = Start::of(was);
        let unit = Unit::of(start.seconds);
        let projects = project_choices(fields, machine, start.path.as_ref(), cx);
        let sessions = session_choices(fields, machine, start.session.as_ref(), cx);
        let shown = fields.project.as_ref();
        let shown = shown.filter(|shown| shown.machine == *machine);
        let path = start.path.or_else(|| shown.map(|shown| shown.path.clone()));
        let agent = was.and_then(|was| was.agent.clone());
        let mode = was.and_then(|was| PermissionMode::from_wire(was.permission_mode?));
        let agents = agent_choices(agent.as_ref(), Vec::new());

        let mut input = |text: String, placeholder: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(text)
            })
        };
        let text = |text: Option<&String>| text.cloned().unwrap_or_default();
        let limit = was.and_then(|was| was.daily_limit);
        let (name, every, check, limit) = (
            input(text(was.map(|was| &was.name)), "morning-summary"),
            input((start.seconds / unit.seconds()).to_string(), ""),
            input(
                text(was.and_then(|was| was.check.as_ref())),
                "gh issue list --json url --jq '.[].url'",
            ),
            input(limit.map_or_default(|limit| limit.to_string()), "50"),
        );
        let prompt = text(was.map(|was| &was.prompt));
        let mut form = Self {
            triggers: fields.triggers.clone(),
            machine: machine.clone(),
            place: pull_requests::on(machine),
            takes,
            is_agents,
            name,
            prompt: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(PROMPT_ROWS.0, PROMPT_ROWS.1)
                    .placeholder("Summarize what changed since yesterday")
                    .default_value(prompt)
            }),
            runs: cx.new(|cx| choices(run_choices(takes), Some(&start.runs), window, cx)),
            daily: time_field(&start.daily, window, cx),
            every,
            unit,
            once_at: moment_picker(start.once_at, window, cx),
            checks_from: moment_picker(start.checks_from, window, cx),
            goes: match start.session {
                Some(_) => Goes::Existing,
                None => Goes::New,
            },
            project: cx.new(|cx| choices(projects, path.as_ref(), window, cx).searchable(true)),
            session: cx
                .new(|cx| choices(sessions, start.session.as_ref(), window, cx).searchable(true)),
            check,
            limit,
            agent: cx.new(|cx| choices(agents, Some(&agent), window, cx).searchable(true)),
            agents_unread: None,
            mode: cx.new(|cx| choices(mode_choices(), Some(&mode), window, cx)),
            advanced: was.is_some_and(|was| {
                was.daily_limit.is_some()
                    || was.agent.is_some()
                    || was.permission_mode.is_some()
                    || (was.check.is_some() && start.runs != Runs::OnceFound)
            }),
            touched: false,
            saves: Saves::default(),
            tried: Tried::Not,
            exit: Exit::default(),
            waits: waits_while(cx, |this: &Self, _| this.touched && !this.exit.is_closed()),
            edits: Vec::new(),
            base,
        };
        form.edits = form.follow(window, cx);
        if takes.agent_and_mode {
            form.read_agents(window, cx);
        }
        form
    }

    /// Hears of each change the user makes, and of the machine's connection.
    fn follow(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> Vec<Subscription> {
        let inputs = [&self.name, &self.every, &self.check, &self.limit];
        let inputs = inputs.map(|input| {
            cx.subscribe_in(
                input,
                window,
                |this: &mut Self, _, event, window, cx| match event {
                    InputEvent::Change => this.edited(cx),
                    InputEvent::PressEnter { .. } => settle::save(this, window, cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            )
        });
        let moments = [&self.once_at, &self.checks_from].map(|picker| {
            cx.subscribe(picker, |this: &mut Self, _, _: &DatePickerEvent, cx| {
                this.edited(cx);
            })
        });
        let others = [
            cx.subscribe(&self.prompt, |this, _, event, cx| {
                if let InputEvent::Change = event {
                    this.edited(cx);
                }
            }),
            cx.subscribe(&self.daily, |this, _, _: &TimeFieldEvent, cx| {
                this.edited(cx);
            }),
            picked(&self.runs, cx),
            picked(&self.project, cx),
            picked(&self.session, cx),
            picked(&self.agent, cx),
            picked(&self.mode, cx),
            settle::follow(&self.triggers, window, cx),
        ];
        inputs.into_iter().chain(moments).chain(others).collect()
    }

    /// Fills in the agents a trigger's sessions can run as: those of the
    /// user's home, as rho takes none that a project defines itself.
    fn read_agents(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let triggers = self.triggers.read(cx);
        let Some(daemon) = triggers.daemon(&self.machine).cloned() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let read = daemon.agents(None).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match read {
                    Ok(listed) => {
                        let listed = listed.into_iter().flat_map(|listed| listed.agents);
                        let ids = listed
                            .filter(|agent| !agent.runtimes.is_empty())
                            .map(|agent| agent.id);
                        let base = this.base.as_ref().and_then(|base| base.agent.as_ref());
                        let items = agent_choices(base, ids.collect());
                        this.agent.update(cx, |select, cx| {
                            let selected = select.selected_value().cloned().flatten();
                            select.set_items(SearchableVec::new(items), window, cx);
                            select.set_selected_value(&selected, window, cx);
                        });
                    }
                    Err(why) => this.agents_unread = Some(why.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The user changed something: what rho said of the last save no longer
    /// applies.
    fn edited(&mut self, cx: &mut Context<'_, Self>) {
        self.touched = true;
        self.saves.edited();
        cx.notify();
    }

    /// Whether which trigger it is is settled: rho knows one by its name, so
    /// another name is another trigger, and one just sent may be there.
    fn is_placed(&self) -> bool {
        self.base.is_some() || self.saves.is_unanswered()
    }

    fn runs(&self, cx: &App) -> Runs {
        let picked = self.runs.read(cx).selected_value().copied();
        picked.unwrap_or(Runs::Daily)
    }

    /// The trigger as the fields hold it, or what keeps them from being one.
    fn draft(&self, cx: &App) -> Result<Trigger, Vec<Problem>> {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let mut problems = Vec::new();
        let name = text(&self.name);
        let known = self.triggers.read(cx).get(&self.machine, &name);
        // One of its own may be listed before its save is answered.
        if known.is_some() && !self.is_placed() && !self.saves.is_busy() {
            problems.push(Problem::NameTaken);
        }
        // The stand-in is never sent, as a problem goes with it.
        let mut needed = |value: Option<u64>, problem| {
            value.unwrap_or_else(|| {
                problems.push(problem);
                0
            })
        };
        let every = text(&self.every).parse::<u64>().ok();
        let every = every.and_then(|every| every.checked_mul(self.unit.seconds()));
        let runs = self.runs(cx);
        let when = match runs {
            Runs::Daily => Some(TriggerTime::Daily {
                at: Moment::Time(self.daily.read(cx).time()).to_iso(),
            }),
            Runs::Every => Some(TriggerTime::Every {
                seconds: needed(every, Problem::Interval),
            }),
            Runs::OnceAt => Some(TriggerTime::Once {
                at: Some(needed(moment(&self.once_at, cx), Problem::Moment)),
                every_seconds: None,
            }),
            Runs::OnceFound => Some(TriggerTime::Once {
                at: moment(&self.checks_from, cx),
                every_seconds: Some(needed(every, Problem::Interval)),
            }),
            Runs::ByHand => None,
        };
        let check = Some(text(&self.check)).filter(|check| !check.is_empty());
        if runs == Runs::OnceFound && check.is_none() {
            problems.push(Problem::Check);
        }
        let limit = Some(text(&self.limit)).filter(|limit| !limit.is_empty() && !runs.is_once());
        let limit = limit.and_then(|limit| {
            let limit = limit.parse::<u32>().ok();
            if limit.is_none() {
                problems.push(Problem::Limit);
            }
            limit
        });
        let target = match self.goes {
            Goes::New => {
                let path = self.project.read(cx).selected_value().cloned();
                path.map(|path| TriggerTarget::Workspace { path })
                    .ok_or(Problem::Project)
            }
            Goes::Existing => {
                let session = self.session.read(cx).selected_value().cloned();
                session
                    .map(|session| TriggerTarget::Session {
                        session: session.into(),
                    })
                    .ok_or(Problem::Session)
            }
        };
        let target = match target {
            Ok(target) if problems.is_empty() => target,
            Ok(_) => return Err(problems),
            Err(problem) => {
                problems.push(problem);
                return Err(problems);
            }
        };
        let mut trigger = Trigger::new(name, self.prompt.read(cx).value(), target);
        trigger.when = when;
        trigger.check = check.filter(|_| runs != Runs::OnceAt);
        trigger.daily_limit = limit;
        // As its switch in the list has it by now.
        trigger.paused = match (known, &self.base) {
            (Some(known), _) => known.trigger.paused,
            (None, Some(base)) => base.paused,
            (None, None) => false,
        };
        if self.goes == Goes::New {
            trigger.agent = self.agent.read(cx).selected_value().cloned().flatten();
            let mode = self.mode.read(cx).selected_value().copied().flatten();
            trigger.permission_mode = mode.map(PermissionMode::to_wire);
        }
        Ok(trigger)
    }
}

/// Tells the form that the user picked something in `select`.
fn picked<T: Clone + PartialEq + 'static>(
    select: &Entity<Choices<T>>,
    cx: &mut Context<'_, TriggerForm>,
) -> Subscription {
    cx.subscribe(
        select,
        |this, _, _: &SelectEvent<SearchableVec<Choice<T>>>, cx| this.edited(cx),
    )
}

/// When a trigger can run, as far as its machine's rho `takes` it.
fn run_choices(takes: Takes) -> Vec<Choice<Runs>> {
    [
        Runs::Daily,
        Runs::Every,
        Runs::OnceAt,
        Runs::OnceFound,
        Runs::ByHand,
    ]
    .into_iter()
    .filter(|runs| takes.once || !runs.is_once())
    .map(|runs| Choice::new(runs, runs.label()))
    .collect()
}

/// The modes new sessions can open in, after the one any there gets.
fn mode_choices() -> Vec<Choice<Option<PermissionMode>>> {
    let modes = PermissionMode::ALL.map(|mode| Choice::new(Some(mode), mode.label()));
    [Choice::new(None, "Default")]
        .into_iter()
        .chain(modes)
        .collect()
}

/// A field for a time of day, at `at`.
fn time_field(
    at: &str,
    window: &mut Window,
    cx: &mut Context<'_, TriggerForm>,
) -> Entity<TimeFieldState> {
    cx.new(|cx| {
        let mut field = TimeFieldState::new(window, cx).precision(TimePrecision::Minute);
        if let Some(Moment::Time(at)) = FieldKind::Time.moment(at) {
            field.set_time(at, window, cx);
        }
        field
    })
}

/// A picker of a moment on this device's clock, at the Unix second `at`.
fn moment_picker(
    at: Option<u64>,
    window: &mut Window,
    cx: &mut Context<'_, TriggerForm>,
) -> Entity<DatePickerState> {
    let local = at
        .and_then(|at| DateTime::from_timestamp(i64::try_from(at).ok()?, 0))
        .map(|at| at.with_timezone(&Local).format(MOMENT).to_string());
    cx.new(|cx| {
        let mut picker = DatePickerState::new(window, cx)
            .date_format("%Y-%m-%d %H:%M")
            .time_precision(TimePrecision::Minute);
        if let Some(Moment::Time(morning)) = FieldKind::Time.moment(MORNING) {
            picker = picker.default_time(morning);
        }
        let shown = local.and_then(|local| FieldKind::DateTime.moment(&local));
        if let Some(Moment::DateTime(at)) = shown {
            picker.set_date_time(at, window, cx);
        }
        picker
    })
}

/// How a moment goes between the picker's time type and chrono's, which
/// knows this device's zone.
const MOMENT: &str = "%Y-%m-%dT%H:%M";

/// The Unix second `picker` is at; `None` for none, or one that this
/// device's clock skips.
fn moment(picker: &Entity<DatePickerState>, cx: &App) -> Option<u64> {
    let at = picker.read(cx).date_time().start()?;
    let at = NaiveDateTime::parse_from_str(&Moment::DateTime(at).to_iso(), MOMENT).ok()?;
    let at = at.and_local_timezone(Local).earliest()?;
    u64::try_from(at.timestamp()).ok()
}

/// `machine`'s projects, and the folder `used` by the trigger edited.
fn project_choices(
    fields: &TriggersFields,
    machine: &MachineId,
    used: Option<&PathBuf>,
    cx: &App,
) -> Vec<Choice<PathBuf>> {
    let home = fields.workspaces.read(cx).home(machine);
    let projects = fields.projects.read(cx);
    let roots = projects.roots().filter(|root| root.machine == *machine);
    let mut paths: Vec<PathBuf> = roots.map(|root| root.path.clone()).collect();
    paths.extend(used.filter(|used| !paths.contains(used)).cloned());
    let choice = |path: PathBuf| {
        let title = tilde(&path, home.as_deref());
        Choice::new(path, title)
    };
    paths.into_iter().map(choice).collect()
}

/// `machine`'s sessions, the last used first, each with its project, and the
/// one `used` by the trigger edited.
fn session_choices(
    fields: &TriggersFields,
    machine: &MachineId,
    used: Option<&SessionId>,
    cx: &App,
) -> Vec<Choice<SessionId>> {
    let (sidebar, workspaces) = (fields.sidebar.read(cx), fields.workspaces.read(cx));
    let mut rows: Vec<_> = sidebar
        .rows()
        .filter(|row| row.id.machine == *machine && !row.only_heard())
        .collect();
    rows.sort_by_key(|row| Reverse(row.updated));
    let choice = |row: &rho_ui_core::session_list::Row| {
        let project = &workspaces.get(row.workspace).short_name;
        let title = format!("{} · {project}", row.display_title());
        Choice::new(row.id.id.clone(), title)
    };
    let mut sessions: Vec<_> = rows.into_iter().map(choice).collect();
    let unlisted = used.filter(|used| {
        let key = SessionKey::new(machine.clone(), (*used).clone());
        sidebar.row(&key).is_none()
    });
    sessions.extend(unlisted.map(|session| {
        let title = format!("Session {}", short_id(session.as_str()));
        Choice::new(session.clone(), title)
    }));
    sessions
}

/// The agents `ids`, after the default one, and the one `used` by the trigger
/// edited.
fn agent_choices(used: Option<&String>, mut ids: Vec<String>) -> Vec<Choice<Option<String>>> {
    ids.extend(used.filter(|used| !ids.contains(used)).cloned());
    let named = ids.into_iter().map(|id| Choice::new(Some(id.clone()), id));
    [Choice::new(None, "Default")]
        .into_iter()
        .chain(named)
        .collect()
}
