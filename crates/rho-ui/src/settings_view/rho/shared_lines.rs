//! What Settings → Rho says of a setting that machines keep the same, on the
//! page of all machines and on that of one: a [`Line`] for each machine that
//! differs, with the answers it offers, and the values a conflict is settled
//! on. [`super::shared_rows`] draws them.
//!
//! What a machine isn't known to have is never said of it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{App, SharedString};
use rho_ui_core::{
    agent_settings::{selection_name, SettingChange, SettingKey, SettingValue},
    shared_setup::{
        plain, Allows, Classifier, Effect, Held, Machine, Pending, Reading, Row, Shared,
        SharedValue, Side, Standing, NOT_SET,
    },
};

use super::SettingRef;
use crate::{
    machines::MachineId,
    session_settings::BYPASS_ALLOWS,
    shared_changes::{held_on, Offer, Offers, Scope, SharedChanges},
    shared_setup::pending_words,
    words::listed,
};

/// How one setting stands on one machine or on all, under its name.
pub(super) struct Line {
    pub(super) icon: Option<Lucide>,
    /// Whether a person has to settle something.
    pub(super) warns: bool,
    pub(super) text: String,
    pub(super) answers: Vec<Answer>,
}

impl Line {
    fn new(text: impl Into<String>) -> Self {
        Self {
            icon: None,
            warns: false,
            text: text.into(),
            answers: Vec::new(),
        }
    }

    fn answer(mut self, does: Does, shared: &SharedChanges) -> Self {
        let on = does.machines().iter().filter_map(|id| shared.machine(id));
        let on: Vec<SharedString> = on.map(|machine| machine.name.clone().into()).collect();
        self.answers.push(Answer {
            does,
            on: listed(&on),
            asks: false,
        });
        self
    }

    fn conflict() -> Self {
        Self {
            icon: Some(Lucide::TriangleAlert),
            warns: true,
            ..Self::new("Conflict")
        }
    }
}

/// A button of a [`Line`].
#[derive(Clone)]
pub(super) struct Answer {
    pub(super) does: Does,
    /// The machines it is about, by name.
    pub(super) on: String,
    /// Whether it opens a question first, by [`asks`].
    pub(super) asks: bool,
}

impl Answer {
    pub(super) fn label(&self) -> SharedString {
        let words = self.does.words();
        if self.asks {
            format!("{words}…").into()
        } else {
            words
        }
    }
}

#[derive(Clone)]
pub(super) enum Does {
    RemoveOverride(MachineId),
    /// Uses the shared value there, which reads as this.
    Use(MachineId, String),
    KeepSeparate(Vec<MachineId>),
    /// Shows what the shared value allows there, and asks.
    Review(MachineId),
    /// Tries the shared value there again.
    TryAgain(MachineId),
    /// Passes the shared value on there again.
    PassOn(MachineId),
    SignIn(MachineId),
    /// Updates Rho there.
    Update(MachineId),
}

impl Does {
    /// The machines it is about.
    pub(super) fn machines(&self) -> &[MachineId] {
        match self {
            Self::KeepSeparate(machines) => machines,
            Self::RemoveOverride(machine)
            | Self::Use(machine, _)
            | Self::Review(machine)
            | Self::TryAgain(machine)
            | Self::PassOn(machine)
            | Self::SignIn(machine)
            | Self::Update(machine) => std::slice::from_ref(machine),
        }
    }

    pub(super) fn id(&self) -> &'static str {
        match self {
            Self::RemoveOverride(_) => "remove-override",
            Self::Use(..) => "use-shared",
            Self::KeepSeparate(_) => "keep-separate",
            Self::Review(_) => "review",
            Self::TryAgain(_) | Self::PassOn(_) => "retry",
            Self::SignIn(_) => "sign-in",
            Self::Update(_) => "update",
        }
    }

    fn words(&self) -> SharedString {
        match self {
            Self::RemoveOverride(_) => "Remove override".into(),
            Self::Use(_, value) => use_verb(value).into(),
            Self::KeepSeparate(_) => "Keep separate".into(),
            Self::Review(_) => "Review".into(),
            Self::TryAgain(_) | Self::PassOn(_) => "Retry".into(),
            Self::SignIn(_) => "Sign in…".into(),
            Self::Update(_) => "Update".into(),
        }
    }
}

/// What stands where a setting's control goes.
pub(super) enum Settles {
    /// Its control.
    Control,
    /// A person picks one of these first.
    Between(Offers),
    /// Its group is to be settled, but every value offered has this here.
    Same(String),
}

/// That a value which reads `value` is used, as a question's title has it.
pub(super) fn use_words(value: &str) -> String {
    if value == NOT_SET {
        "Unset".to_owned()
    } else {
        format!("Use {value}")
    }
}

/// What a button says that uses a value which reads `value`. A value can be
/// longer than a button has room for, so the text beside the button says it.
pub(super) fn use_verb(value: &str) -> &'static str {
    if value == NOT_SET {
        "Unset"
    } else {
        "Use"
    }
}

/// How `value`, one of a whole group, has setting `key`, told apart from
/// how `others` have it.
fn member_text(
    reading: &Reading,
    key: &SettingKey,
    value: &SharedValue,
    others: &[&SharedValue],
) -> Option<String> {
    let change = value.iter().find(|change| change.key() == key)?;
    Some(reading.text_of(key, &vec![change.clone()], value, others))
}

/// How `value`, one of `row`'s, reads beside `others`: a setting of the
/// group alone, where only that differs, or the group's own and what differs
/// with it.
pub(super) fn differing_text(
    reading: &Reading,
    row: &Row,
    value: &SharedValue,
    others: &[&SharedValue],
) -> String {
    let differs = |key: &&SettingKey| {
        let own = reading.value_of(value, key);
        others
            .iter()
            .any(|other| reading.value_of(other, key) != own)
    };
    let members: Vec<&SettingKey> = row.members.iter().filter(differs).collect();
    match members.as_slice() {
        [one] if **one != row.item => member_text(reading, one, value, others),
        _ => None,
    }
    .unwrap_or_else(|| reading.text(&row.item, value, others))
}

/// The machines `side` is from, but for `held`'s own, by name.
pub(super) fn from_names(shared: &SharedChanges, side: &Side, held: &Held) -> String {
    let own = shared.machine(&held.machine).and_then(Machine::daemon);
    let from = side.from.iter().filter(|daemon| Some(*daemon) != own);
    let names: Vec<String> = from.map(|id| shared.overview().name_of(id)).collect();
    names.join(", ")
}

/// The setting at which the page says something of `a` beside `b`, values of
/// `row`: each one they differ in, or the group's own when they do the same.
fn says_at(
    reading: &Reading,
    row: &Row,
    key: &SettingKey,
    a: &SharedValue,
    b: &SharedValue,
) -> bool {
    let differs = |key: &SettingKey| reading.value_of(a, key) != reading.value_of(b, key);
    if row.members.iter().any(differs) {
        differs(key)
    } else {
        *key == row.item
    }
}

/// Whether a person can have `held`'s machine use `side`: only what it would
/// allow there, in full, can be agreed to.
pub(super) fn effects(held: &Held, side: &Side) -> Option<Vec<Effect>> {
    match held.allows(&side.value) {
        Allows::Effects(effects) => Some(effects),
        Allows::Unknown | Allows::UpdateRequired => None,
    }
}

/// A machine that syncs, and what it said.
pub(super) fn read_machine<'a>(
    shared: &'a SharedChanges,
    machine: &MachineId,
) -> Option<(&'a Machine, &'a Reading)> {
    let machine = shared.machine(machine)?;
    Some((machine, machine.reach.reading()?))
}

/// What the page of `scope` says of setting `key`.
pub(super) fn lines(shared: &SharedChanges, scope: &Scope, key: &SettingKey) -> Vec<Line> {
    let mut lines = lines_of(shared, scope, key);
    for answer in lines.iter_mut().flat_map(|line| &mut line.answers) {
        answer.asks = asks(shared, (scope, key), &answer.does);
    }
    lines
}

/// Whether the page of one machine offers to remove its override, which takes
/// back the same value as a reset. On the page of all, that is another's.
pub(super) fn offers_removal(shared: &SharedChanges, scope: &Scope, key: &SettingKey) -> bool {
    if *scope == Scope::All {
        return false;
    }
    let lines = lines_of(shared, scope, key);
    let mut answers = lines.iter().flat_map(|line| &line.answers);
    answers.any(|answer| matches!(answer.does, Does::RemoveOverride(_)))
}

fn lines_of(shared: &SharedChanges, scope: &Scope, key: &SettingKey) -> Vec<Line> {
    let Some(row) = shared.row(key) else {
        return Vec::new();
    };
    match scope {
        Scope::One(machine) => held_on(row, machine)
            .and_then(|held| line_on_one(shared, row, key, held))
            .into_iter()
            .collect(),
        Scope::All => {
            let mut lines = Vec::new();
            if let Settles::Between(offers) = settles(shared, key) {
                let line = Line::conflict();
                lines.push(if offers.unanswered.is_empty() {
                    line
                } else {
                    line.answer(Does::KeepSeparate(offers.unanswered), shared)
                });
            }
            match &row.shared {
                // While one value is on its way to all, the control shows it,
                // and what each had is over.
                Shared::Separate if shared.lacks_one_value(scope, key) => {
                    lines.extend(separate_lines(shared, row, key));
                }
                Shared::Separate | Shared::Conflict(_) => {}
                Shared::Value(side) => {
                    let machines = row.machines.iter();
                    lines.extend(
                        machines.filter_map(|held| line_on_all(shared, row, key, held, side)),
                    );
                }
            }
            lines
        }
    }
}

/// What each machine has of a setting they keep separately: one line, and
/// one for each that someone had keep its own.
fn separate_lines(shared: &SharedChanges, row: &Row, key: &SettingKey) -> Vec<Line> {
    let others: Vec<_> = row.machines.iter().filter_map(Held::local).collect();
    let mut has = Vec::new();
    let mut kept = Vec::new();
    for held in &row.machines {
        let Some((machine, reading)) = read_machine(shared, &held.machine) else {
            continue;
        };
        let local = held.local().filter(|_| shared.is_awake(&held.machine));
        let Some(text) = local.and_then(|local| member_text(reading, key, local, &others)) else {
            continue;
        };
        let text = format!("{}: {text}", machine.name);
        if held.standing == Standing::Override {
            kept.push(Line::new(format!("Override on {text}")));
        } else {
            has.push(text);
        }
    }
    let has = (!has.is_empty()).then(|| Line::new(has.join(" · ")));
    has.into_iter().chain(kept).collect()
}

/// What the page of All machines says of `held` beside the shared `side`. Of
/// one that is away, which may have changed since, only that the value is
/// still to come there.
fn line_on_all(
    shared: &SharedChanges,
    row: &Row,
    key: &SettingKey,
    held: &Held,
    side: &Side,
) -> Option<Line> {
    let (machine, reading) = read_machine(shared, &held.machine)?;
    let local = held.local();
    let here = local.map_or(*key == row.item, |local| {
        says_at(reading, row, key, local, &side.value)
    });
    if !here {
        return None;
    }
    let name = &machine.name;
    let id = held.machine.clone();
    if !shared.is_awake(&id) && held.standing != Standing::Pending(Pending::NotThere) {
        return None;
    }
    match &held.standing {
        Standing::Override => {
            let text = member_text(reading, key, local?, &[&side.value])?;
            let line = Line::new(format!("Override on {name}: {text}"));
            Some(if effects(held, side).is_some() {
                line.answer(Does::RemoveOverride(id), shared)
            } else {
                line
            })
        }
        Standing::Pending(why) => Some(pending_line(shared, why, held, side, Some(name))),
        Standing::ApprovalRequired => Some(approval_line(shared, name, held, side)),
        // Picking the shared value isn't enough where that says less than
        // what it allows.
        Standing::Unanswered => {
            let says_all = match held.allows(&side.value) {
                Allows::Effects(effects) => {
                    let synced = shared.synced();
                    synced.says(&id, &row.item, local?, &side.value, &effects)
                }
                Allows::UpdateRequired => false,
                Allows::Unknown => true,
            };
            (!says_all).then(|| approval_line(shared, name, held, side))
        }
        Standing::Synced | Standing::Separate | Standing::Conflict | Standing::Unknown => None,
    }
}

/// That `held`'s machine, `name`, waits for a person to approve `side`.
fn approval_line(shared: &SharedChanges, name: &str, held: &Held, side: &Side) -> Line {
    let line = Line {
        warns: true,
        ..Line::new(format!("Approval required on {name}"))
    };
    review(shared, line, held, side)
}

/// `line` with what lets a person approve `side`, or why they can't here.
fn review(shared: &SharedChanges, mut line: Line, held: &Held, side: &Side) -> Line {
    match held.allows(&side.value) {
        Allows::Effects(_) if shared.is_awake(&held.machine) => {
            line.answer(Does::Review(held.machine.clone()), shared)
        }
        Allows::UpdateRequired => {
            line.text.push_str(" · Rho UI update required");
            line
        }
        Allows::Effects(_) | Allows::Unknown => line,
    }
}

/// Why the shared `side` isn't in use on `held`'s machine, named `on` where
/// the page is about more than that one.
fn pending_line(
    shared: &SharedChanges,
    why: &Pending,
    held: &Held,
    side: &Side,
    on: Option<&str>,
) -> Line {
    let words = pending_words(why);
    let text = match (on, why) {
        (None, _) => words.to_string(),
        (Some(name), Pending::Refused(_)) => format!("{name}: {words}"),
        (Some(name), _) => format!("{words} on {name}"),
    };
    let id = held.machine.clone();
    let awake = shared.is_awake(&id);
    let does = match why {
        Pending::NotThere => awake.then_some(Does::PassOn(id)),
        Pending::UpdateRequired => Some(Does::Update(id)),
        Pending::SignInRequired { .. } => Some(Does::SignIn(id)),
        Pending::Refused(_) => {
            let can_follow = awake && effects(held, side).is_some();
            can_follow.then_some(Does::TryAgain(id))
        }
    };
    let line = Line {
        warns: matches!(why, Pending::Refused(_)),
        ..Line::new(text)
    };
    match does {
        Some(does) => line.answer(does, shared),
        None => line,
    }
}

/// What the page of `held`'s machine says of it beside what all share.
fn line_on_one(shared: &SharedChanges, row: &Row, key: &SettingKey, held: &Held) -> Option<Line> {
    let (_, reading) = read_machine(shared, &held.machine)?;
    let side = match &row.shared {
        Shared::Value(side) => side,
        Shared::Conflict(_) => {
            return (!matches!(settles(shared, key), Settles::Same(_))).then(Line::conflict)
        }
        Shared::Separate => return None,
    };
    let local = held.local()?;
    if !says_at(reading, row, key, local, &side.value) {
        return None;
    }
    let theirs = member_text(reading, key, &side.value, &[local])?;
    let id = held.machine.clone();
    let all = || Line::new(format!("All machines: {theirs}"));
    let can_follow = shared.is_awake(&id) && effects(held, side).is_some();
    match &held.standing {
        Standing::Override if can_follow => Some(all().answer(Does::RemoveOverride(id), shared)),
        Standing::Override => Some(all()),
        Standing::Unanswered => {
            let mut line = Line {
                warns: true,
                icon: Some(Lucide::TriangleAlert),
                ..all()
            };
            if can_follow {
                line = line.answer(Does::Use(id.clone(), theirs.clone()), shared);
            }
            Some(line.answer(Does::KeepSeparate(vec![id]), shared))
        }
        Standing::ApprovalRequired => {
            let from = from_names(shared, side, held);
            let text = if from.is_empty() {
                // It made the change itself, and waits all the same.
                format!("All machines: {theirs}")
            } else {
                format!("Change from {from}: {theirs}")
            };
            Some(review(shared, Line::new(text), held, side))
        }
        Standing::Pending(why) => {
            let mut line = pending_line(shared, why, held, side, None);
            line.text = format!("All machines: {theirs} · {}", line.text);
            Some(line)
        }
        Standing::Synced | Standing::Separate | Standing::Conflict | Standing::Unknown => None,
    }
}

/// What the page of All machines has where the control of `key` goes.
pub(super) fn settles(shared: &SharedChanges, key: &SettingKey) -> Settles {
    let settled = shared
        .row(key)
        .and_then(|row| Some((row, shared.offers(row)?)));
    let (Some((row, offers)), Some(reading)) = (settled, shared.describes(key)) else {
        return Settles::Control;
    };
    let Some(first) = offers.values.first().map(|offer| &offer.value) else {
        return Settles::Control;
    };
    let says = |offer: &Offer| says_at(reading, row, key, &offer.value, first);
    if offers.values.iter().skip(1).any(says) {
        Settles::Between(offers)
    } else {
        let text = |value| member_text(reading, key, value, &[]).unwrap_or_default();
        let same = text(first);
        // Left unset in all of them, but automatic only in some.
        let differs = offers.values.iter().any(|offer| text(&offer.value) != same);
        Settles::Same(if differs { NOT_SET.to_owned() } else { same })
    }
}

/// What a reset does to `setting`, one of `resets`, where that reaches other
/// machines or becomes an override: a line, or one for each machine if their
/// defaults differ. Also what Bypass allows, if it turns that on.
pub(super) fn reset_lines(
    setting: &SettingRef,
    resets: &[SettingRef],
    cx: &App,
) -> (Vec<String>, Option<&'static str>) {
    let value = setting.is_shared(cx).then(|| setting.value(cx)).flatten();
    let Some(value) = value else {
        return (Vec::new(), None);
    };
    let shared = setting.shared.read(cx);
    let key = &setting.key;
    // Its group once all of them are reset.
    let members = shared.row(key).map_or_default(|row| row.members.clone());
    let whole: SharedValue = members
        .into_iter()
        .map(|key| {
            let member = SettingRef {
                key: key.clone(),
                ..setting.clone()
            };
            let is_reset = resets.iter().any(|reset| reset.key == key) || !member.is_set(cx);
            match member.value(cx).filter(|_| !is_reset) {
                Some(value) => SettingChange::Set { key, value },
                None => SettingChange::Reset { key },
            }
        })
        .collect();
    // The machines a reset for all reaches, as the others keep their own.
    let reaches = |machine: &MachineId| {
        let held = shared.row(key).and_then(|row| held_on(row, machine));
        shared.is_awake(machine) && held.is_some_and(|held| held.standing == Standing::Synced)
    };
    let mut lines = Vec::new();
    // What a reset for all turns on Bypass from, and whether a line says so.
    let mut bypass = None;
    let mut says_bypass = false;
    for machine in shared.syncing() {
        let is_of = match &setting.scope {
            Scope::All => reaches(&machine.id),
            Scope::One(one) => machine.id == *one,
        };
        let reading = machine.reach.reading();
        let Some(reading) = reading.filter(|reading| reading.spec(key).is_some()) else {
            continue;
        };
        let (key, value) = (key.clone(), value.clone());
        let now = vec![SettingChange::Set {
            key: key.clone(),
            value,
        }];
        let then = vec![SettingChange::Reset { key: key.clone() }];
        let turns_on_bypass = reading.turns_on_bypass(Some(&now), &then);
        let (now, then) = (
            reading.text(&key, &now, &[&then]),
            reading.text_of(&key, &then, &whole, &[&now]),
        );
        let label = reading.label(&setting.key);
        // Of all, also one that gets it later, or once a change on its way
        // is made.
        if turns_on_bypass && (is_of || setting.scope == Scope::All) {
            bypass.get_or_insert_with(|| {
                (
                    label.clone(),
                    machine.name.clone(),
                    format!("{now} → {then}"),
                )
            });
            says_bypass |= is_of;
        }
        if is_of {
            lines.push((machine, label, now, then));
        }
    }
    let same = lines.windows(2).all(|pair| match pair {
        [(_, _, _, one), (_, _, _, other)] => one == other,
        _ => true,
    });
    if same {
        lines.truncate(1);
    }
    let mut lines: Vec<String> = lines
        .into_iter()
        .filter(|(_, _, now, then)| now != then)
        .map(|(machine, label, now, then)| {
            if same {
                format!("{label}: {now} → {then}")
            } else {
                format!("{label} on {}: {now} → {then}", machine.name)
            }
        })
        .collect();
    let warning = bypass.is_some().then_some(BYPASS_ALLOWS);
    if let Some((label, machine, change)) = bypass {
        if !says_bypass {
            lines.push(if lines.is_empty() {
                format!("{label}: {change}")
            } else {
                format!("{label} on {machine}: {change}")
            });
        }
    }
    (lines, warning)
}

/// What using `side` changes on `held`'s machine and allows there, a line
/// each: the settings that change, then each effect they don't say. `None`
/// if one has no words here, as nobody may agree to it unseen.
pub(super) fn review_lines(
    reading: &Reading,
    held: &Held,
    side: &Side,
    allows: &[Effect],
) -> Option<String> {
    let mut lines = Vec::new();
    // Rho of another version may have more in the group, on either side.
    let local = held.local()?;
    let mut changes: Vec<&SettingKey> = Vec::new();
    for key in local.iter().chain(&side.value).map(SettingChange::key) {
        let differs = reading.value_of(local, key) != reading.value_of(&side.value, key);
        if differs && !changes.contains(&key) {
            changes.push(key);
        }
    }
    // A classifier's effect says the change of its setting too, and more.
    let told = |key: &SettingKey| {
        let of =
            |effect: &Effect| matches!(effect, Effect::Classifier { key: of, .. } if of == key);
        allows.iter().any(of)
    };
    for key in changes.iter().filter(|key| !told(key)) {
        let text = |value, other| {
            member_text(reading, key, value, &[other]).unwrap_or_else(|| NOT_SET.to_owned())
        };
        let (from, to) = (text(local, &side.value), text(&side.value, local));
        lines.push(format!("{}: {from} → {to}", reading.label(key)));
    }
    for effect in allows {
        match effect {
            Effect::Mode { key, .. } if changes.contains(&key) => {}
            Effect::Mode { key, from, to } => {
                lines.push(format!(
                    "{}: {} → {}",
                    reading.label(key),
                    plain(from),
                    plain(to)
                ));
            }
            Effect::Classifier { key, from, to } => {
                let (from, to) = (from.as_deref(), to.as_deref());
                lines.push(format!(
                    "{}: {} → {}",
                    reading.label(key),
                    classifier_text(from),
                    classifier_text(to)
                ));
            }
            Effect::Endpoint { key, from, to } => {
                let text = |url: &Option<String>| {
                    url.as_deref()
                        .map_or_else(|| "default address".to_owned(), plain)
                };
                if !changes.contains(&key) {
                    lines.push(format!(
                        "{}: {} → {}",
                        reading.label(key),
                        text(from),
                        text(to)
                    ));
                }
                lines.push(format!(
                    "Your saved API key is sent to the {}.",
                    match to {
                        Some(_) => "new address",
                        None => "default address",
                    }
                ));
            }
            _ => return None,
        }
    }
    Some(lines.join("\n"))
}

/// All a permission classifier is, as a person agrees to it.
fn classifier_text(classifier: Option<&Classifier>) -> String {
    let Some(classifier) = classifier else {
        return NOT_SET.to_owned();
    };
    let mut parts = vec![plain(&selection_name(&classifier.model))];
    let mut part = |name: &str, value: Option<String>| {
        parts.extend(value.map(|value| format!("{name} {}", plain(&value))));
    };
    part("reasoning", classifier.reasoning.clone());
    part("sign-in", classifier.auth.clone());
    part("kind", classifier.kind.clone());
    part(
        "allows from",
        classifier
            .allow_threshold_percent
            .map(|percent| format!("{percent}%")),
    );
    parts.join(", ")
}

/// Whether a person is asked before `does`, at a setting, is done: where it
/// has a machine use a value that allows agents more there than the row says
/// by itself.
pub(super) fn asks(shared: &SharedChanges, at: (&Scope, &SettingKey), does: &Does) -> bool {
    let machine = match does {
        Does::Review(_) => return true,
        Does::RemoveOverride(machine) | Does::Use(machine, _) | Does::TryAgain(machine) => machine,
        Does::KeepSeparate(_) | Does::PassOn(_) | Does::SignIn(_) | Does::Update(_) => {
            return false;
        }
    };
    let asks = || {
        let (_, reading) = read_machine(shared, machine)?;
        let row = shared.row(at.1)?;
        let held = held_on(row, machine)?;
        let Shared::Value(side) = &row.shared else {
            return None;
        };
        let allows = effects(held, side)?;
        let is_unsaid = match does {
            Does::TryAgain(_) => !allows.is_empty(),
            // Beside the others, the row shows what changes to what.
            _ => !says_all(shared, at, row, held, side, &allows),
        };
        Some(is_unsaid || reading.turns_on_bypass(held.local(), &side.value))
    };
    asks().unwrap_or(false)
}

/// Whether the page of `scope` says at the setting `key` all of `allows`,
/// what using `side` allows on `held`'s machine: only a looser mode of `key`
/// itself, whose old and new value are both on screen beside the button. On
/// the page of all machines the new one is what the control shows, unless a
/// person picks between values there.
fn says_all(
    shared: &SharedChanges,
    (scope, key): (&Scope, &SettingKey),
    row: &Row,
    held: &Held,
    side: &Side,
    allows: &[Effect],
) -> bool {
    let shows = |mode: &String| match scope {
        Scope::One(_) => true,
        Scope::All => {
            let control = shared.settings(scope).and_then(|all| all.value(key));
            matches!(settles(shared, key), Settles::Control)
                && matches!(control, Some(SettingValue::Text(shown)) if shown == mode)
        }
    };
    let is_here = |effect: &Effect| matches!(effect, Effect::Mode { key: of, to, .. } if of == key && shows(to));
    let Some(local) = held.local() else {
        return false;
    };
    allows.iter().all(is_here)
        && shared
            .synced()
            .says(&held.machine, &row.item, local, &side.value, allows)
}
