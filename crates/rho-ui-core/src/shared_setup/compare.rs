//! What a person is asked before machines sync: which settings they have in
//! common, and one value for each of the others, or none.

use std::collections::BTreeMap;

use rho_protocol::{methods::SharedValue, SettingKey};

use super::{Allows, Held, Machine, Overview, Reach, Reading, Row, Shared, Side, Specs, Standing};
use crate::MachineId;

/// Several machines' settings, compared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comparison {
    /// The labels of the settings that do the same on every machine, one for
    /// a group that changes together.
    pub matching: Vec<String>,
    /// The others, each with its [`Answer`].
    pub differences: Vec<Difference>,
    pub(super) matched: Vec<Matched>,
}

/// A setting, or a group that changes together, that does the same on every
/// machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Matched {
    pub(super) item: SettingKey,
    /// One machine's value, or the shared one.
    pub(super) value: SharedValue,
    /// What each machine has, which may name a default another leaves unset.
    pub(super) machines: Vec<(MachineId, SharedValue)>,
    is_bypass: bool,
}

/// A setting, or a group that changes together, that differs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    /// The setting's key, or the one that leads its group.
    pub item: SettingKey,
    /// Its label.
    pub label: String,
    /// What each machine that knows the setting has.
    pub machines: Vec<MachineValue>,
    /// The values to choose from, each once.
    pub choices: Vec<Choice>,
    /// What the person chose.
    pub answer: Answer,
}

/// What one machine has of a [`Difference`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineValue {
    /// Which machine.
    pub machine: MachineId,
    /// Its name.
    pub name: String,
    /// Its value, in [`Difference::choices`].
    pub choice: usize,
    /// That value as the machine writes it: it may name a default the choice
    /// leaves unset.
    pub(super) value: SharedValue,
}

/// A value of a [`Difference`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// It in words.
    pub text: String,
    pub(super) value: SharedValue,
    is_bypass: bool,
}

/// What a person wants for a [`Difference`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Answer {
    /// Each machine keeps its own.
    #[default]
    KeepSeparate,
    /// This one of [`Difference::choices`] on every machine.
    Use(usize),
}

/// One line of what the answers change on a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The setting.
    pub label: String,
    /// What the machine has.
    pub from: String,
    /// What it gets.
    pub to: String,
}

/// What the answers change on one machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineChanges {
    /// Which machine.
    pub machine: MachineId,
    /// Its name.
    pub name: String,
    /// At least one.
    pub changes: Vec<Change>,
}

/// How a change reaches a machine that isn't compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Later {
    /// The machine uses it once it wakes.
    Gets,
    /// It lets agents do more there, so the machine asks once it wakes.
    Asks,
    /// Nothing was shared before: if it has another value, a person says
    /// which it should have.
    Chooses,
    /// The machine's settings can't be read, so it may use it or not.
    Unread,
}

/// What the answers change on machines that sync but aren't compared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaterChanges {
    /// The machines' names, at least one.
    pub machines: Vec<String>,
    /// How the changes reach them.
    pub how: Later,
    /// The settings' labels; none where [`NewValue::settings`] has none.
    pub settings: Vec<String>,
}

/// A value to share for a setting, or for a group that changes together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewValue {
    /// The setting's key, or the one that leads its group.
    pub item: SettingKey,
    /// The value, of the whole group.
    pub value: SharedValue,
    /// The labels of the settings it changes; none where what is said beside
    /// [`LaterChanges`] names them already.
    pub settings: Vec<String>,
}

impl Comparison {
    /// Compares the machines of `overview` that were read, whether or not
    /// they sync yet. Left out are a setting only one of them knows, and an
    /// override someone chose, which has its answer.
    pub fn new(overview: &Overview) -> Self {
        let mut comparison = Self::default();
        for row in overview.rows() {
            let held: Vec<(&Machine, &Reading, &SharedValue)> = overview
                .machines()
                .iter()
                .zip(&row.machines)
                .filter(|(_, held)| match held.standing {
                    Standing::Override => false,
                    // It may keep its own, which it can't say now.
                    Standing::Pending(_) => row.shared != Shared::Separate,
                    _ => true,
                })
                .filter_map(|(machine, held)| {
                    Some((machine, machine.reach.reading()?, held.local()?))
                })
                .collect();
            let [(_, first, _), _, ..] = held.as_slice() else {
                continue;
            };
            // On any of them, as their defaults may differ.
            let is_bypass = |value: &SharedValue| {
                let mut readings = held.iter().map(|(_, reading, _)| reading);
                readings.any(|reading| reading.is_bypass(value))
            };
            let mut values: Vec<&SharedValue> = Vec::new();
            let machines: Vec<MachineValue> = held
                .iter()
                .map(|(machine, reading, value)| {
                    // Also to the first machine, whose words the choices have.
                    let same = |known: &&SharedValue| {
                        reading.specs.same(known, value) && first.specs.same(known, value)
                    };
                    let choice = values.iter().position(same).unwrap_or_else(|| {
                        values.push(value);
                        values.len() - 1
                    });
                    MachineValue {
                        machine: machine.id.clone(),
                        name: machine.name.clone(),
                        choice,
                        value: (*value).clone(),
                    }
                })
                .collect();
            let shared = match &row.shared {
                Shared::Separate => &[][..],
                Shared::Value(side) => std::slice::from_ref(side),
                Shared::Conflict(sides) => sides,
            };
            let is_shared = |value: &&SharedValue| {
                let mut sides = shared.iter();
                sides.all(|side| first.specs.same(&side.value, value))
            };
            if let ([value], true) = (values.as_slice(), values.iter().all(is_shared)) {
                comparison.matching.push(first.label(&row.item));
                comparison.matched.push(Matched {
                    is_bypass: is_bypass(value),
                    item: row.item,
                    value: shared.first().map_or(*value, |side| &side.value).clone(),
                    machines: held
                        .iter()
                        .map(|(machine, _, value)| (machine.id.clone(), (*value).clone()))
                        .collect(),
                });
                continue;
            }
            // Those that only a machine not compared has.
            for side in shared {
                if !values.iter().any(|v| first.specs.same(v, &side.value)) {
                    values.push(&side.value);
                }
            }
            let choices = values
                .iter()
                .map(|value| Choice {
                    text: first.specs.text(&row.item, value, &values),
                    value: (*value).clone(),
                    is_bypass: is_bypass(value),
                })
                .collect();
            comparison.differences.push(Difference {
                label: first.label(&row.item),
                item: row.item,
                machines,
                choices,
                answer: Answer::default(),
            });
        }
        comparison
    }

    /// Takes over the answers of `before`, an earlier comparison, to each
    /// difference that is still as the person saw it.
    pub fn keep_answers(&mut self, before: &Self) {
        for difference in &mut self.differences {
            let seen = before.differences.iter().find(|seen| {
                seen.item == difference.item
                    && seen.machines == difference.machines
                    && seen.choices == difference.choices
            });
            if let Some(seen) = seen {
                difference.answer = seen.answer;
            }
        }
    }

    /// What the answers change, machine by machine; one that nothing changes
    /// on is left out.
    pub fn changes(&self) -> Vec<MachineChanges> {
        let mut changed: Vec<MachineChanges> = Vec::new();
        for difference in &self.differences {
            let Answer::Use(chosen) = difference.answer else {
                continue;
            };
            let Some(to) = difference.choices.get(chosen) else {
                continue;
            };
            for held in &difference.machines {
                let Some(from) = difference
                    .choices
                    .get(held.choice)
                    .filter(|_| held.choice != chosen)
                else {
                    continue;
                };
                let change = Change {
                    label: difference.label.clone(),
                    from: from.text.clone(),
                    to: to.text.clone(),
                };
                match changed.iter_mut().find(|m| m.machine == held.machine) {
                    Some(machine) => machine.changes.push(change),
                    None => changed.push(MachineChanges {
                        machine: held.machine.clone(),
                        name: held.name.clone(),
                        changes: vec![change],
                    }),
                }
            }
        }
        changed
    }

    /// Whether the permission mode the machines are to share is Bypass, be it
    /// chosen or what they all have already.
    pub fn shares_bypass(&self) -> bool {
        let chosen = |difference: &Difference| match difference.answer {
            Answer::KeepSeparate => false,
            Answer::Use(at) => difference.choices.get(at).is_some_and(|c| c.is_bypass),
        };
        self.matched.iter().any(|matched| matched.is_bypass) || self.differences.iter().any(chosen)
    }

    /// What the answers change on machines that sync but aren't compared, as
    /// `overview` has them: asleep, or with settings that can't be read. One
    /// not read in this run counts as having what is shared.
    pub fn changes_later(&self, overview: &Overview) -> Vec<LaterChanges> {
        changes_later(overview, &self.published(&overview.only_syncing()))
    }

    /// The answers that make a new shared value where machines share one
    /// already. Where none do, each machine is asked before it takes one.
    /// `syncing` has only machines that sync.
    fn published<'a>(&'a self, syncing: &'a Overview) -> Vec<Published<'a>> {
        let differences = self.differences.iter();
        differences
            .filter_map(|difference| {
                let Answer::Use(chosen) = difference.answer else {
                    return None;
                };
                let row = syncing.row(&difference.item);
                let mut readings = syncing.machines().iter().filter_map(|m| m.reach.reading());
                let published = Published {
                    settings: vec![difference.label.clone()],
                    value: &difference.choices.get(chosen)?.value,
                    specs: &readings
                        .find(|reading| reading.spec(&row.item).is_some())?
                        .specs,
                    row,
                };
                (!published.is_shared()).then_some(published)
            })
            .collect()
    }
}

impl Overview {
    /// What sharing `values` changes on machines that sync but don't answer
    /// now, as [`Comparison::changes_later`] says it.
    pub fn changes_later(&self, values: &[NewValue]) -> Vec<LaterChanges> {
        let among = self.only_syncing();
        let published = values.iter().filter_map(|new| {
            let mut readings = among.machines().iter().filter_map(|m| m.reach.reading());
            let published = Published {
                settings: new.settings.clone(),
                row: among.row(&new.item),
                value: &new.value,
                specs: &readings
                    .find(|reading| reading.spec(&new.item).is_some())?
                    .specs,
            };
            let is_new = published.sides().is_empty() || !published.is_shared();
            is_new.then_some(published)
        });
        changes_later(self, &published.collect::<Vec<_>>())
    }
}

/// What `chosen` changes on the machines of `overview` that sync but don't
/// answer, or whose settings can't be read.
fn changes_later(overview: &Overview, chosen: &[Published<'_>]) -> Vec<LaterChanges> {
    let mut later: Vec<LaterChanges> = Vec::new();
    for syncing in overview.syncing() {
        let mut machines = overview.machines().iter();
        let machine = machines.find(|machine| Some(&machine.id) == syncing.machine.as_ref());
        let reading = machine.and_then(|machine| machine.reach.reading());
        let reading = reading.filter(|reading| reading.trouble().is_none());
        let can_be_read = match machine.map(|machine| &machine.reach) {
            Some(Reach::Read(_)) if reading.is_some() => continue,
            None | Some(Reach::Asleep(_)) => true,
            Some(_) => false,
        };
        let mut changes: BTreeMap<Later, Vec<String>> = BTreeMap::new();
        for published in chosen {
            let known = machine.zip(reading);
            if let Some(how) = published.lands_on(known) {
                let how = if can_be_read { how } else { Later::Unread };
                let settings = changes.entry(how).or_default();
                settings.extend(published.settings.iter().cloned());
            }
        }
        for (how, settings) in changes {
            let alike = |known: &&mut LaterChanges| known.how == how && known.settings == settings;
            match later.iter_mut().find(alike) {
                Some(known) => known.machines.push(syncing.name.clone()),
                None => later.push(LaterChanges {
                    machines: vec![syncing.name.clone()],
                    how,
                    settings,
                }),
            }
        }
    }
    later
}

/// One answer that makes a new shared value.
struct Published<'a> {
    settings: Vec<String>,
    row: Row,
    value: &'a SharedValue,
    /// What a machine that knows the setting says of it.
    specs: &'a Specs,
}

impl Published<'_> {
    /// The values shared so far.
    fn sides(&self) -> &[Side] {
        match &self.row.shared {
            Shared::Separate => &[],
            Shared::Value(side) => std::slice::from_ref(side),
            Shared::Conflict(sides) => sides,
        }
    }

    /// Whether the value is what is shared already, if anything is.
    fn is_shared(&self) -> bool {
        self.sides()
            .iter()
            .all(|side| self.specs.same(&side.value, self.value))
    }

    /// What the value does on a machine that takes it later; `None` when
    /// nothing. `machine` is `None` for one whose settings aren't known.
    fn lands_on(&self, machine: Option<(&Machine, &Reading)>) -> Option<Later> {
        if self.sides().is_empty() {
            let mut machines = self.row.machines.iter();
            let held =
                machine.and_then(|(machine, _)| machines.find(|held| held.machine == machine.id));
            let keeps = held.is_some_and(|held| held.standing == Standing::Override);
            let local = held.and_then(Held::local);
            let has = keeps || local.is_some_and(|local| self.specs.same(local, self.value));
            return (!has).then_some(Later::Chooses);
        }
        let asks = if let Some((machine, reading)) = machine {
            let mut machines = self.row.machines.iter();
            let held = machines.find(|held| held.machine == machine.id)?;
            if !held.follows_shared(&reading.specs, self.value) {
                return None;
            }
            match held.allows(self.value) {
                Allows::Effects(effects) => !effects.is_empty(),
                Allows::UpdateRequired => true,
                Allows::Unknown => reading.specs.asks(held.local()?, self.value),
            }
        } else {
            let mut sides = self.sides().iter();
            sides.any(|side| self.specs.asks(&side.value, self.value))
        };
        Some(if asks { Later::Asks } else { Later::Gets })
    }
}
